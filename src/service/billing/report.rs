//! Date-bounded original-currency billing reports.

use std::collections::BTreeMap;
use std::str::FromStr;

use axum::http::StatusCode;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};

use crate::billing::fx::{RateSnapshot, convert_totals};
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::attempts::attempt_json;
use super::common::database_api_error;

/// Filters bounded expense reports.
#[derive(Debug, Deserialize)]
pub(crate) struct ReportQuery {
    /// Inclusive start date in the configured statistics timezone.
    pub from: NaiveDate,
    /// Inclusive end date in the configured statistics timezone.
    pub to: NaiveDate,
    /// Optional project identity.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider identity.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model identity.
    #[serde(default, alias = "modelId")]
    pub model_id: Option<String>,
    /// Page of recent attempts, one-based.
    #[serde(default)]
    pub page: Option<i64>,
}

/// Computes `/api/v1/billing/report` payload for HTTP and WebSocket channels.
pub(crate) async fn query_billing_report_value(
    state: &AppState,
    query: &ReportQuery,
) -> Result<Value, ApiError> {
    if query.from > query.to
        || (query.to - query.from).num_days() >= 366
        || query
            .page
            .is_some_and(|page| !(1..=100_000).contains(&page))
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "billing_unavailable",
        ));
    };
    let offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
    let bounds = FixedOffset::east_opt(offset).and_then(|timezone| {
        Some((
            query
                .from
                .and_hms_opt(0, 0, 0)?
                .and_local_timezone(timezone)
                .single()?
                .to_utc(),
            query
                .to
                .succ_opt()?
                .and_hms_opt(0, 0, 0)?
                .and_local_timezone(timezone)
                .single()?
                .to_utc(),
        ))
    });
    let Some((from, to)) = bounds else {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    };
    build_report(pool, state, query, from, to)
        .await
        .map_err(|error| database_api_error(&error))
}

/// Queries the report and converts only when all source currencies have usable rates.
#[allow(clippy::too_many_lines)]
async fn build_report(
    pool: &PgPool,
    state: &AppState,
    q: &ReportQuery,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Value, anyhow::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let predicate = "created_at >= $1 AND created_at < $2 AND ($3::text IS NULL OR project_id=$3) AND ($4::text IS NULL OR provider_id=$4) AND ($5::text IS NULL OR model_id=$5)";
    let totals_sql = format!(
        "SELECT billing_currency, SUM(billing_amount)::text AS amount, COUNT(*) AS count FROM request_logs WHERE {predicate} AND billing_amount IS NOT NULL GROUP BY billing_currency ORDER BY billing_currency"
    );
    let daily_sql = format!(
        "SELECT (created_at AT TIME ZONE 'UTC' + make_interval(secs => $6::int))::date::text AS day, billing_currency, SUM(billing_amount)::text AS amount FROM request_logs WHERE {predicate} AND billing_amount IS NOT NULL GROUP BY day, billing_currency ORDER BY day, billing_currency"
    );
    let counts_sql = format!(
        "SELECT COUNT(*) FILTER (WHERE billing_amount IS NULL) AS unpriced, COUNT(*) AS attempts FROM request_logs WHERE {predicate}"
    );
    let rows_sql = format!(
        "SELECT request_uid, parent_request_uid, attempt_index, created_at, project_id, provider_id, model_id, status_code, billing_currency, billing_amount::text AS amount, billing_status, billing_details FROM request_logs WHERE {predicate} ORDER BY created_at DESC, id DESC LIMIT 51 OFFSET $6"
    );
    let totals = sqlx::query(&totals_sql)
        .bind(from)
        .bind(to)
        .bind(&q.project_id)
        .bind(&q.provider_id)
        .bind(&q.model_id)
        .fetch_all(&mut *tx)
        .await?;
    let daily = sqlx::query(&daily_sql)
        .bind(from)
        .bind(to)
        .bind(&q.project_id)
        .bind(&q.provider_id)
        .bind(&q.model_id)
        .bind(crate::db::timezone_offset_secs(&state.config.ui.timezone))
        .fetch_all(&mut *tx)
        .await?;
    let counts = sqlx::query(&counts_sql)
        .bind(from)
        .bind(to)
        .bind(&q.project_id)
        .bind(&q.provider_id)
        .bind(&q.model_id)
        .fetch_one(&mut *tx)
        .await?;
    let rows = sqlx::query(&rows_sql)
        .bind(from)
        .bind(to)
        .bind(&q.project_id)
        .bind(&q.provider_id)
        .bind(&q.model_id)
        .bind((q.page.unwrap_or(1) - 1) * 50)
        .fetch_all(&mut *tx)
        .await?;
    let mut amounts = BTreeMap::new();
    let mut summaries = Vec::new();
    for row in totals {
        let currency: String = row.try_get("billing_currency")?;
        let amount: String = row.try_get("amount")?;
        amounts.insert(currency.clone(), Decimal::from_str(&amount)?);
        summaries.push(json!({ "currency": currency, "amount": amount, "count": row.try_get::<i64,_>("count")? }));
    }
    let raw: Option<Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    let snapshot: Option<RateSnapshot> = raw.map(serde_json::from_value).transpose()?;
    let display = state.config.billing.display_currency.as_deref();
    let converted = display
        .and_then(|currency| (!amounts.is_empty()).then_some(currency))
        .and_then(|currency| convert_totals(&amounts, currency, snapshot.as_ref()));
    let daily: Vec<Value> = daily.into_iter().map(|row| Ok(json!({ "date": row.try_get::<String,_>("day")?, "currency": row.try_get::<String,_>("billing_currency")?, "amount": row.try_get::<String,_>("amount")? }))).collect::<Result<_,sqlx::Error>>()?;
    let mut grouped: BTreeMap<String, BTreeMap<String, Decimal>> = BTreeMap::new();
    for item in &daily {
        if let (Some(date), Some(currency), Some(amount)) = (
            item["date"].as_str(),
            item["currency"].as_str(),
            item["amount"].as_str(),
        ) {
            grouped
                .entry(date.to_owned())
                .or_default()
                .insert(currency.to_owned(), Decimal::from_str(amount)?);
        }
    }
    let daily_converted: BTreeMap<String, Option<String>> = grouped
        .into_iter()
        .map(|(date, amounts)| {
            (
                date,
                display
                    .and_then(|currency| convert_totals(&amounts, currency, snapshot.as_ref()))
                    .map(|value| value.to_string()),
            )
        })
        .collect();
    let catalog = state.catalog.load();
    let has_next = rows.len() > 50;
    let items: Vec<Value> = rows
        .into_iter()
        .take(50)
        .map(|row| attempt_json(&row, &catalog.directory, display, snapshot.as_ref()))
        .collect::<Result<_, _>>()?;
    Ok(
        json!({ "totals": summaries, "daily": daily, "dailyConverted": daily_converted, "attempts": counts.try_get::<i64,_>("attempts")?, "unpriced": counts.try_get::<i64,_>("unpriced")?,
        "items": items, "hasNext": has_next, "displayCurrency": display, "convertedTotal": converted.map(|value| value.to_string()), "fx": snapshot }),
    )
}
