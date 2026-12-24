//! Recent request log queries and row projections.

use std::str::FromStr;

use anyhow::Result;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::Value;
use sqlx::{PgPool, Row};

use crate::billing::fx_history::{self, History};
use crate::catalog::RuntimeCatalog;
use crate::models::{RecentRequestItem, RecentRequestsResponse};

use super::{catalog_filter_options, normalize_pagination};

/// Queries paginated request logs for `GET /api/v1/stats/recent-requests`.
///
/// # Errors
/// Returns an error if the database query fails.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn query_recent_requests(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    tz_offset: i32,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_id: Option<&str>,
    status: Option<&str>,
    model_type: Option<&str>,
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
        WHERE ($1::TEXT IS NULL OR project_id = $1 OR ($1='system' AND project_id IS NULL))
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .bind(model_type)
    .fetch_one(&mut *tx)
    .await?;

    let rows = sqlx::query(
        r"
        SELECT
            request_uid, created_at,
            COALESCE(project_id,'system') AS project_id, COALESCE(call_model_id,'health_probe') AS call_model_id,
            CASE WHEN project_id IS NULL THEN script_state->'healthProbe' END AS probe,
            provider_id, model_id,
            route_rule_id, model_type, route_reason, attempt_index, status_code, is_stream,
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
        WHERE ($1::TEXT IS NULL OR project_id = $1 OR ($1='system' AND project_id IS NULL))
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        ORDER BY created_at DESC, id DESC
        LIMIT $8 OFFSET $9
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .bind(model_type)
    .bind(i64::from(clamped_size))
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;
    let history = if display_currency.is_some() {
        fx_history::load_for_log_rows(pool, &rows, tz_offset).await?
    } else {
        History::default()
    };
    let mut items = Vec::with_capacity(rows.len());

    for row in &rows {
        items.push(map_recent_request_row(
            row,
            catalog,
            display_currency,
            &history,
            tz_offset,
        )?);
    }

    let (page, page_size, total_pages) = normalize_pagination(clamped_page, clamped_size, total);
    let has_next = page < total_pages;
    let (mut projects, providers, models) = catalog_filter_options(catalog);
    projects.insert(
        0,
        crate::models::FilterEntityItem {
            id: "system".into(),
            slug: "system".into(),
            name: "系统".into(),
            icon: "system".into(),
            is_deleted: false,
        },
    );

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
pub(super) fn request_cache_hit_rate(
    input: i64,
    cache_read: i64,
    reported: Option<bool>,
) -> Option<f64> {
    ((reported == Some(true) || (reported.is_none() && cache_read > 0))
        && input > 0
        && cache_read >= 0
        && cache_read <= input)
        .then_some((cache_read as f64) * 100.0 / (input as f64))
}

/// Maps one `request_logs` row into a `RecentRequestItem` with catalog directory resolution and FX conversion.
fn map_recent_request_row(
    row: &sqlx::postgres::PgRow,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    history: &History,
    tz_offset: i32,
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
    let route = route_rule_id
        .as_ref()
        .and_then(|id| catalog.directory.routes.get(id));

    let created_at: DateTime<Utc> = row.try_get("created_at")?;
    let billing_currency: Option<String> = row.try_get("billing_currency")?;
    let billing_amount: Option<String> = row.try_get("billing_amount")?;
    let billing_converted_amount = match (&billing_currency, &billing_amount, display_currency) {
        (Some(currency), Some(amount), Some(target)) => {
            Decimal::from_str(amount).ok().and_then(|dec| {
                let day = super::local_stat_date(created_at, tz_offset);
                history
                    .convert_amount(dec, currency, target, day)
                    .map(|v| v.to_string())
            })
        }
        _ => None,
    };

    let input_tokens: i64 = row.try_get("input_tokens")?;
    let cache_read_tokens: i64 = row.try_get("cache_read_tokens")?;
    let cache_reported: Option<bool> = row.try_get("cache_read_reported")?;
    let cache_hit_rate = request_cache_hit_rate(input_tokens, cache_read_tokens, cache_reported);

    Ok(RecentRequestItem {
        probe: row.try_get("probe")?,
        request_uid: row.try_get("request_uid")?,
        created_at,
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
        route_rule_name: route.map(|r| r.name.clone()),
        route_rule_icon: route.map(|r| r.icon.clone()),
        route_rule_unavailable: route.is_none_or(|r| r.is_deleted),
        attempt_index: row.try_get("attempt_index")?,
        has_retries: row.try_get("has_retries")?,
        status_code: row.try_get("status_code")?,
        upstream_status_code: row.try_get("upstream_status_code")?,
        downstream_status_code: row.try_get("downstream_status_code")?,
        upstream_outcome: row.try_get("upstream_outcome")?,
        downstream_outcome: row.try_get("downstream_outcome")?,
        token_source: row.try_get("token_source")?,
        cache_hit_rate,
        model_type: row
            .try_get::<String, _>("model_type")
            .unwrap_or_else(|_| "chat".to_string()),
        route_reason: row.try_get("route_reason")?,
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
