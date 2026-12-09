//! Compatibility facade for PostgreSQL request logging, statistics, and telemetry reads.

use std::collections::BTreeMap;

use std::str::FromStr;

use anyhow::Result;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use tracing::warn;
use uuid::Uuid;

use crate::billing::fx::{RateSnapshot, convert_totals};
use crate::catalog::RuntimeCatalog;

pub mod catalog;
mod pool;
mod request_logs;
mod stats;
use crate::metrics_cache::{MetricSample, MetricsCache};
use crate::models::{RecentRequestItem, RecentRequestsResponse, RequestLogRecord};
pub use pool::init_db_pool;
#[cfg(test)]
use request_logs::persist_request_log;
pub use request_logs::{LogWriterHandle, LogWriterStats};
use request_logs::{insert_request_log_rows_batch, upsert_daily_stats_batch};
pub use stats::{
    catalog_filter_options, normalize_pagination, query_daily_models, query_leaderboard,
    query_overview,
};

/// Records an operational lifecycle event into `system_events`.
pub async fn log_system_event(
    pool: &PgPool,
    event_type: &str,
    level: &str,
    message: &str,
    details: Value,
) {
    let res = sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind(event_type)
    .bind(level)
    .bind(message)
    .bind(details)
    .execute(pool)
    .await;

    if let Err(err) = res {
        warn!(event_type, error = %err, "failed to record system_events entry");
    }
}

/// Resolves display timezone offset seconds (`Asia/Shanghai` -> `+08:00`, fallback UTC `0`).
#[must_use]
pub fn timezone_offset_secs(timezone: &str) -> i32 {
    match timezone.trim() {
        "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" => 8 * 3600,
        "Asia/Tokyo" => 9 * 3600,
        _ => 0,
    }
}

/// Converts a UTC timestamp into a calendar `NaiveDate` in the configured display offset.
#[must_use]
pub fn local_stat_date(ts: DateTime<Utc>, offset_secs: i32) -> NaiveDate {
    let offset = FixedOffset::east_opt(offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap_or_else(unreachable_fallback_offset));
    ts.with_timezone(&offset).date_naive()
}

/// Pure const fallback offset (+00:00) without `.unwrap()` / `.expect()`.
const fn unreachable_fallback_offset() -> FixedOffset {
    match FixedOffset::east_opt(0) {
        Some(off) => off,
        None => unreachable!(),
    }
}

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
        SELECT provider_id, model_id, created_at, decode_tps, ttft_ms, status_code
        FROM request_logs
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
        let status_code: i32 = row.try_get("status_code")?;
        samples.push((
            provider_id,
            model_id,
            MetricSample {
                timestamp: created_at,
                decode_tps,
                ttft_ms,
                is_error: status_code >= 400 || status_code == 0,
            },
        ));
    }

    let count = samples.len();
    cache.warmup(samples);
    Ok(count)
}

/// Sample model profile used by `seed_demo`.
#[allow(clippy::missing_docs_in_private_items)]
struct DemoModelEntry<'a> {
    provider_id: &'a str,
    model_id: &'a str,
    project_id: &'a str,
    call_model_id: &'a str,
    route_rule_id: Option<&'a str>,
    base_tps: f64,
    base_ttft: f64,
}

/// Builds sample entries from real active catalog short-hash IDs so foreign keys are satisfied.
fn collect_demo_entries(catalog: &RuntimeCatalog) -> Vec<DemoModelEntry<'_>> {
    let Some(project) = catalog.projects.first() else {
        return Vec::new();
    };
    let Some(call_model) = project.call_models.first() else {
        return Vec::new();
    };
    let route_rule_id = catalog.routes.first().map(|r| r.id.as_str());
    let mut model_pool = Vec::new();
    for p in &catalog.providers {
        for m in p.models.iter().take(3) {
            let (base_tps, base_ttft) = match p.slug.as_str() {
                "deepseek" => (92.0, 380.0),
                "opencode" => (138.0, 260.0),
                "bailian" => (154.0, 210.0),
                "antigravity" => (168.0, 190.0),
                "codex" => (118.0, 310.0),
                _ => (108.0, 320.0),
            };
            model_pool.push(DemoModelEntry {
                provider_id: &p.id,
                model_id: &m.id,
                project_id: &project.id,
                call_model_id: &call_model.id,
                route_rule_id,
                base_tps,
                base_ttft,
            });
            if model_pool.len() >= 10 {
                return model_pool;
            }
        }
    }
    model_pool
}

/// Deterministic Xorshift64 helper for reproducible demo telemetry.
fn next_demo_rand(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Synthesizes one realistic demo `RequestLogRecord` for `day_base`.
fn build_demo_record(
    entry: &DemoModelEntry<'_>,
    day_base: DateTime<Utc>,
    idx: u64,
    rng_state: &mut u64,
) -> RequestLogRecord {
    let base_tps = entry.base_tps;
    let base_ttft = entry.base_ttft;

    let jitter_secs = i64::try_from((next_demo_rand(rng_state) % 43_200) + idx * 17).unwrap_or(60);
    let ts = day_base - Duration::seconds(jitter_secs);

    let input_tokens = i64::try_from(1_400 + (next_demo_rand(rng_state) % 28_000)).unwrap_or(2_000);
    let output_tokens = i64::try_from(220 + (next_demo_rand(rng_state) % 2_600)).unwrap_or(500);
    let cache_read_tokens = if next_demo_rand(rng_state) % 10 < 7 {
        (input_tokens * i64::try_from(25 + (next_demo_rand(rng_state) % 55)).unwrap_or(40)) / 100
    } else {
        0
    };
    let reasoning_tokens = if next_demo_rand(rng_state).is_multiple_of(2) {
        output_tokens / 3
    } else {
        0
    };
    let total_tokens = input_tokens + output_tokens;

    #[allow(clippy::cast_precision_loss)]
    let tps_factor = 0.82 + ((next_demo_rand(rng_state) % 38) as f64) / 100.0;
    let decode_tps = (base_tps * tps_factor).max(12.0);

    #[allow(clippy::cast_precision_loss)]
    let ttft_factor = 0.78 + ((next_demo_rand(rng_state) % 52) as f64) / 100.0;
    let ttft_ms = (base_ttft * ttft_factor).max(75.0);

    #[allow(clippy::cast_precision_loss)]
    let generation_duration_ms = (output_tokens as f64 / decode_tps) * 1000.0;
    let total_duration_ms = ttft_ms + generation_duration_ms;
    #[allow(clippy::cast_precision_loss)]
    let e2e_tps = (output_tokens as f64 / (total_duration_ms / 1000.0)).max(1.0);
    let attempt_index: i16 = if next_demo_rand(rng_state).is_multiple_of(25) {
        2
    } else {
        1
    };
    let uid = Uuid::new_v4();

    RequestLogRecord {
        request_uid: uid,
        parent_request_uid: Some(uid),
        attempt_index,
        created_at: ts,
        started_at: ts,
        interrupted: false,
        raw_usage: None,
        catalog_snapshot: None,
        project_id: entry.project_id.to_string(),
        call_model_id: entry.call_model_id.to_string(),
        provider_id: entry.provider_id.to_string(),
        model_id: entry.model_id.to_string(),
        route_rule_id: entry.route_rule_id.map(str::to_string),
        is_stream: true,
        status_code: 200,
        upstream_status_code: Some(200),
        upstream_outcome: Some("success".to_string()),
        downstream_status_code: Some(200),
        downstream_outcome: Some("delivered".to_string()),
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_read_reported: Some(true),
        cache_creation_tokens: 0,
        reasoning_tokens,
        extra_tokens: BTreeMap::new(),
        total_tokens,
        ttft_ms,
        first_token_observed: Some(true),
        total_duration_ms,
        generation_duration_ms,
        decode_tps,
        e2e_tps,
        gateway_overhead_ms: 4.5,
        routing_ms: 2.8,
        attempt_prep_ms: 1.7,
        upstream_header_ms: (ttft_ms * 0.45).max(12.0),
        finish_reason: Some("stop".to_string()),
        reasoning_effort: Some("high".to_string()),
        token_source: "upstream_usage".to_string(),
        script_state: json!({}),
        error_message: None,
        request_headers: None,
        request_body: None,
        response_body: None,
    }
}

/// Seeds `days` of realistic multi-model, multi-provider demo telemetry into PostgreSQL
/// so all 4 layers of the read-only telemetry dashboard display rich data immediately.
///
/// # Errors
/// Returns an error if database writes fail.
pub async fn seed_demo(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    engine: &crate::script_engine::ScriptEngine,
    tz_offset_secs: i32,
    days: u32,
) -> Result<usize> {
    let entries = collect_demo_entries(catalog);
    if entries.is_empty() {
        return Ok(0);
    }
    let now = Utc::now();
    let total_days = i64::from(days.max(1));
    let mut tx = pool.begin().await?;
    let mut inserted = 0usize;
    let mut rng_state: u64 = 0x5EED_CAFE_BABE_1234;

    for offset in (0..total_days).rev() {
        let activity_roll = next_demo_rand(&mut rng_state) % 10;
        if offset > 21 && activity_roll == 0 {
            continue;
        }

        let day_base = now - Duration::days(offset);
        let reqs_today = if offset < 7 {
            10 + (next_demo_rand(&mut rng_state) % 12)
        } else {
            4 + (next_demo_rand(&mut rng_state) % 14)
        };

        for idx in 0..reqs_today {
            let pick = usize::try_from(next_demo_rand(&mut rng_state)).unwrap_or(0) % entries.len();
            let mut rec = build_demo_record(&entries[pick], day_base, idx, &mut rng_state);
            let billing = crate::billing::evaluate_record_billing(engine, &mut rec).await;
            let single = std::slice::from_ref(&rec);
            let inserted_ids =
                insert_request_log_rows_batch(&mut tx, single, std::slice::from_ref(&billing))
                    .await?;
            upsert_daily_stats_batch(&mut tx, tz_offset_secs, single, &inserted_ids).await?;
            inserted += 1;
        }
    }

    sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind("demo_seeded")
    .bind("info")
    .bind(format!(
        "Seeded {inserted} demo requests across {total_days} days"
    ))
    .bind(json!({ "days": total_days, "requests": inserted }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(inserted)
}

/// Queries paginated request logs for `GET /api/v1/stats/recent-requests`.
///
/// # Errors
/// Returns an error if the database query fails.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn query_recent_requests(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_id: Option<&str>,
    status: Option<&str>,
    start_time: Option<DateTime<Utc>>,
    end_time: Option<DateTime<Utc>>,
    page: u32,
    page_size: u32,
) -> Result<RecentRequestsResponse> {
    let status_filter = match status {
        Some("success" | "error") => status,
        _ => None,
    };
    let clamped_size = page_size.clamp(1, 100);
    let clamped_page = page.max(1);
    let offset = i64::from(clamped_page - 1) * i64::from(clamped_size);

    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;

    let total: i64 = sqlx::query_scalar(
        r"
        SELECT COUNT(*)
        FROM request_logs
        WHERE ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .fetch_one(&mut *tx)
    .await?;

    let rows = sqlx::query(
        r"
        SELECT
            request_uid, created_at,
            project_id, call_model_id,
            provider_id, model_id,
            route_rule_id, attempt_index, status_code, is_stream,
            (attempt_index > 1 OR EXISTS (
                SELECT 1 FROM request_logs AS retry
                WHERE retry.parent_request_uid = COALESCE(log.parent_request_uid, log.request_uid)
                  AND retry.attempt_index > 1
            )) AS has_retries,
            upstream_status_code, downstream_status_code, upstream_outcome, downstream_outcome, token_source, cache_read_reported,
            input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
            reasoning_tokens, extra_tokens, total_tokens,
            ttft_ms, first_token_observed, total_duration_ms, decode_tps, e2e_tps,
            billing_currency, billing_amount::text AS billing_amount, billing_status
        FROM request_logs AS log
        WHERE ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
        ORDER BY created_at DESC, id DESC
        LIMIT $7 OFFSET $8
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .bind(i64::from(clamped_size))
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;

    let raw_fx: Option<Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;

    let fx_snapshot: Option<RateSnapshot> = raw_fx.map(serde_json::from_value).transpose()?;
    let mut items = Vec::with_capacity(rows.len());

    for row in &rows {
        items.push(map_recent_request_row(
            row,
            catalog,
            display_currency,
            fx_snapshot.as_ref(),
        )?);
    }

    let (page, page_size, total_pages) = normalize_pagination(clamped_page, clamped_size, total);
    let has_next = page < total_pages;
    let (projects, providers, models) = catalog_filter_options(catalog);

    Ok(RecentRequestsResponse {
        items,
        page,
        page_size,
        total,
        total_pages,
        has_next,
        display_currency: display_currency.map(str::to_string),
        projects,
        providers,
        models,
    })
}

/// Calculates cache-read percentage only when the counters establish a valid denominator.
#[allow(clippy::cast_precision_loss)]
fn request_cache_hit_rate(input: i64, cache_read: i64, reported: Option<bool>) -> Option<f64> {
    ((reported == Some(true) || (reported.is_none() && cache_read > 0))
        && input > 0
        && cache_read >= 0
        && cache_read <= input)
        .then(|| (cache_read as f64) * 100.0 / (input as f64))
}

/// Maps one `request_logs` row into a `RecentRequestItem` with catalog directory resolution and FX conversion.
fn map_recent_request_row(
    row: &sqlx::postgres::PgRow,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    fx_snapshot: Option<&RateSnapshot>,
) -> Result<RecentRequestItem> {
    let project_id: String = row.try_get("project_id")?;
    let call_model_id: String = row.try_get("call_model_id")?;
    let pid: String = row.try_get("provider_id")?;
    let mid: String = row.try_get("model_id")?;
    let route_rule_id: Option<String> = row.try_get("route_rule_id")?;

    let (project_slug, project_name, project_icon, _) =
        catalog.directory.project_display(&project_id);
    let (call_model_slug, call_model_name, call_model_icon, _) =
        catalog.directory.call_model_display(&call_model_id);
    let (provider_slug, provider_name, provider_icon, _) = catalog.directory.provider_display(&pid);
    let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);
    let route_rule_name = catalog
        .directory
        .route_display(route_rule_id.as_deref())
        .map(|(_, name, _)| name);

    let billing_currency: Option<String> = row.try_get("billing_currency")?;
    let billing_amount: Option<String> = row.try_get("billing_amount")?;
    let billing_converted_amount = match (&billing_currency, &billing_amount, display_currency) {
        (Some(currency), Some(amount), Some(target)) => {
            Decimal::from_str(amount).ok().and_then(|dec| {
                let values = BTreeMap::from([(currency.clone(), dec)]);
                convert_totals(&values, target, fx_snapshot).map(|v| v.to_string())
            })
        }
        _ => None,
    };

    let input_tokens: i64 = row.try_get("input_tokens")?;
    let cache_read_tokens: i64 = row.try_get("cache_read_tokens")?;
    let cache_reported: Option<bool> = row.try_get("cache_read_reported")?;
    let cache_hit_rate = request_cache_hit_rate(input_tokens, cache_read_tokens, cache_reported);

    Ok(RecentRequestItem {
        request_uid: row.try_get("request_uid")?,
        created_at: row.try_get("created_at")?,
        project_id,
        project_slug,
        project_name,
        project_icon,
        call_model_id,
        call_model_slug,
        call_model_name,
        call_model_icon,
        provider_id: pid,
        provider_slug,
        provider_name,
        provider_icon,
        model_id: mid,
        model_slug,
        model_name,
        model_icon,
        route_rule_id,
        route_rule_name,
        attempt_index: row.try_get("attempt_index")?,
        has_retries: row.try_get("has_retries")?,
        status_code: row.try_get("status_code")?,
        upstream_status_code: row.try_get("upstream_status_code")?,
        downstream_status_code: row.try_get("downstream_status_code")?,
        upstream_outcome: row.try_get("upstream_outcome")?,
        downstream_outcome: row.try_get("downstream_outcome")?,
        token_source: row.try_get("token_source")?,
        cache_hit_rate,
        is_stream: row.try_get("is_stream")?,
        input_tokens,
        output_tokens: row.try_get("output_tokens")?,
        cache_read_tokens,
        cache_creation_tokens: row.try_get("cache_creation_tokens")?,
        reasoning_tokens: row.try_get("reasoning_tokens")?,
        extra_tokens: row
            .try_get::<Value, _>("extra_tokens")
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        total_tokens: row.try_get("total_tokens")?,
        ttft_ms: row.try_get("ttft_ms")?,
        first_token_observed: row.try_get("first_token_observed")?,
        total_duration_ms: row.try_get("total_duration_ms")?,
        decode_tps: row.try_get("decode_tps")?,
        e2e_tps: row.try_get("e2e_tps")?,
        billing_currency,
        billing_amount,
        billing_converted_amount,
        billing_status: row.try_get("billing_status")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DatabaseConfig;

    #[test]
    fn request_cache_rate_preserves_unknown_and_validates_input() {
        assert_eq!(request_cache_hit_rate(100, 80, Some(true)), Some(80.0));
        assert_eq!(request_cache_hit_rate(100, 0, Some(true)), Some(0.0));
        assert_eq!(request_cache_hit_rate(100, 0, None), None);
        assert_eq!(request_cache_hit_rate(100, 20, None), Some(20.0));
        assert_eq!(request_cache_hit_rate(100, 20, Some(false)), None);
        assert_eq!(request_cache_hit_rate(0, 0, Some(true)), None);
        assert_eq!(request_cache_hit_rate(100, 101, Some(true)), None);
    }

    #[test]
    fn pagination_bounds_and_total_pages() {
        assert_eq!(normalize_pagination(0, 0, 0), (1, 1, 1));
        assert_eq!(normalize_pagination(1, 20, 0), (1, 20, 1));
        assert_eq!(normalize_pagination(1, 20, 20), (1, 20, 1));
        assert_eq!(normalize_pagination(2, 20, 21), (2, 20, 2));
        assert_eq!(normalize_pagination(3, 500, 250), (3, 100, 3));
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn recent_requests_filter_both_open_ends_and_count(pool: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'test')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
        let times = [
            "2026-12-01T00:00:00Z",
            "2026-12-02T00:00:00Z",
            "2026-12-03T00:00:00Z",
        ];
        for time in &times {
            sqlx::query("INSERT INTO request_logs (request_uid, created_at, project_id, call_model_id, provider_id, model_id, status_code, is_stream) VALUES ($1, $2, 'prj_11111111', 'cml_11111111', 'prv_11111111', 'mdl_11111111', 200, true)")
                .bind(Uuid::new_v4())
                .bind(DateTime::parse_from_rfc3339(time)?.with_timezone(&Utc))
                .execute(&pool).await?;
        }
        let catalog = RuntimeCatalog::new(vec![], vec![], vec![]);
        let start = DateTime::parse_from_rfc3339(times[1])?.with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(times[2])?.with_timezone(&Utc);
        let query = |from, to| {
            query_recent_requests(
                &pool, &catalog, None, None, None, None, None, from, to, 1, 1,
            )
        };
        let both = query(Some(start), Some(end)).await?;
        assert_eq!(both.total, 1);
        assert_eq!(both.items[0].created_at, start);
        assert_eq!(query(None, Some(end)).await?.total, 2);
        assert_eq!(query(Some(start), None).await?.total, 2);
        assert_eq!(query(None, None).await?.total, 3);
        Ok(())
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn billing_persists_unpriced_and_deduplicates_request_uid(pool: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'k-test')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_route_rules (id, slug, position, name, icon) VALUES ('rte_11111111', 'r1', 0, 'R1', 'openrouter')").execute(&pool).await?;

        let now = Utc::now();
        let mut rng = 5;
        let entry = DemoModelEntry {
            provider_id: "prv_11111111",
            model_id: "mdl_11111111",
            project_id: "prj_11111111",
            call_model_id: "cml_11111111",
            route_rule_id: Some("rte_11111111"),
            base_tps: 10.0,
            base_ttft: 20.0,
        };
        let mut record = build_demo_record(&entry, now, 0, &mut rng);
        let config = DatabaseConfig::default();
        let engine =
            crate::script_engine::ScriptEngine::new(crate::config::ScriptEngineConfig::default());
        persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
        persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
        let status: String =
            sqlx::query_scalar("SELECT billing_status FROM request_logs WHERE request_uid=$1")
                .bind(record.request_uid)
                .fetch_one(&pool)
                .await?;
        assert_eq!(status, "unpriced");
        let count: i64 = sqlx::query_scalar(
            "SELECT request_count FROM daily_model_stats WHERE provider_id='prv_11111111'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(count, 1);
        Ok(())
    }
}
