//! Retry-chain billing lookup services.

use std::str::FromStr;

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

use crate::billing::fx_history::{self, History};
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::database_api_error;

/// Query for all upstream attempts of one original request.
#[derive(Debug, Deserialize)]
pub(crate) struct AttemptsQuery {
    /// Identifier of any logged attempt in the group.
    #[serde(alias = "requestUid")]
    pub request_uid: Uuid,
    /// One-based page of attempts.
    #[serde(default)]
    pub page: Option<i64>,
}

/// Computes `/api/v1/billing/attempts` and `/api/v1/stats/billing/attempts` payload.
pub(crate) async fn query_billing_attempts_value(
    state: &AppState,
    query: &AttemptsQuery,
) -> Result<Value, ApiError> {
    query_billing_attempts_page_value(state, query, 50).await
}

/// Computes a retry-chain page with an internal page size while preserving the public API default.
pub(crate) async fn query_billing_attempts_page_value(
    state: &AppState,
    query: &AttemptsQuery,
    page_size: usize,
) -> Result<Value, ApiError> {
    if query
        .page
        .is_some_and(|page| !(1..=100_000).contains(&page))
        || !(1..=50).contains(&page_size)
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "billing_unavailable",
        ));
    };
    match fetch_attempts(pool, state, query, page_size).await {
        Ok(Some(result)) => Ok(result),
        Ok(None) => Err(ApiError::new(StatusCode::NOT_FOUND, "request_not_found")),
        Err(error) => Err(database_api_error(&error)),
    }
}

/// Reads a retry chain and converts each attempt on its own billing date.
async fn fetch_attempts(
    pool: &PgPool,
    state: &AppState,
    query: &AttemptsQuery,
    page_size: usize,
) -> Result<Option<Value>, anyhow::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let root: Option<Uuid> = sqlx::query_scalar(
        "SELECT coalesce(parent_request_uid,request_uid) FROM request_logs WHERE request_uid=$1",
    )
    .bind(query.request_uid)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(root) = root else {
        return Ok(None);
    };
    let fetch_limit = i64::try_from(page_size + 1).unwrap_or(51);
    let offset = (query.page.unwrap_or(1) - 1) * i64::try_from(page_size).unwrap_or(50);
    let rows = sqlx::query(
        "SELECT request_uid, parent_request_uid, attempt_index, created_at, project_id, provider_id, model_id, status_code, billing_currency, billing_amount::text AS amount, billing_status, billing_details FROM request_logs WHERE parent_request_uid=$1 OR (request_uid=$1 AND parent_request_uid IS NULL) ORDER BY attempt_index, created_at, id LIMIT $3 OFFSET $2",
    ).bind(root).bind(offset).bind(fetch_limit).fetch_all(&mut *tx).await?;
    let totals = sqlx::query("SELECT billing_currency, sum(billing_amount)::text AS amount, count(*) AS count FROM request_logs WHERE (parent_request_uid=$1 OR (request_uid=$1 AND parent_request_uid IS NULL)) AND billing_amount IS NOT NULL AND billing_currency IS NOT NULL GROUP BY billing_currency ORDER BY billing_currency")
        .bind(root).fetch_all(&mut *tx).await?;
    let unpriced: i64 = sqlx::query_scalar("SELECT count(*) FROM request_logs WHERE (parent_request_uid=$1 OR (request_uid=$1 AND parent_request_uid IS NULL)) AND (billing_amount IS NULL OR billing_currency IS NULL)")
        .bind(root).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    let catalog = state.catalog.load();
    let display = state.config.billing.display_currency.as_deref();
    let tz_offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
    let has_next = rows.len() > page_size;
    let rows = &rows[..rows.len().min(page_size)];
    let history = if display.is_some() {
        fx_history::load_for_log_rows(pool, rows, tz_offset).await?
    } else {
        History::default()
    };
    let items: Vec<Value> = rows
        .iter()
        .map(|row| attempt_json(row, &catalog.directory, display, &history, tz_offset))
        .collect::<Result<_, _>>()?;
    let totals: Vec<Value> = totals.iter().map(|row| Ok(json!({"currency":row.try_get::<String,_>("billing_currency")?,"amount":row.try_get::<String,_>("amount")?,"count":row.try_get::<i64,_>("count")?}))).collect::<Result<_,sqlx::Error>>()?;
    Ok(Some(
        json!({"requestUid":root,"items":items,"totals":totals,"unpriced":unpriced,"hasNext":has_next}),
    ))
}

/// Serializes one attempt with an optional reference conversion and directory name resolution.
pub(super) fn attempt_json(
    row: &PgRow,
    directory: &crate::models::EntityDirectory,
    display: Option<&str>,
    history: &History,
    tz_offset: i32,
) -> Result<Value, sqlx::Error> {
    let project_id = row
        .try_get::<Option<String>, _>("project_id")?
        .unwrap_or_else(|| "system".into());
    let provider_id: String = row.try_get("provider_id")?;
    let model_id: String = row.try_get("model_id")?;
    let (_, project_name, _, _) = directory.project_display(&project_id);
    let (_, provider_name, _, _) = directory.provider_display(&provider_id);
    let (_, model_name, _, _) = directory.model_display(&provider_id, &model_id);
    let created_at: DateTime<Utc> = row.try_get("created_at")?;
    let currency: Option<String> = row.try_get("billing_currency")?;
    let amount: Option<String> = row.try_get("amount")?;
    let converted = match (&currency, &amount, display) {
        (Some(currency), Some(amount), Some(target)) => {
            let value =
                Decimal::from_str(amount).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
            let day = crate::db::local_stat_date(created_at, tz_offset);
            history
                .convert_amount(value, currency, target, day)
                .map(|value| value.to_string())
        }
        _ => None,
    };
    Ok(json!({
        "requestUid": row.try_get::<Uuid,_>("request_uid")?, "parentRequestUid": row.try_get::<Option<Uuid>,_>("parent_request_uid")?,
        "attemptIndex": row.try_get::<i16,_>("attempt_index")?, "createdAt": created_at,
        "projectId": project_id, "projectName": project_name,
        "providerId": provider_id, "providerName": provider_name,
        "modelId": model_id, "modelName": model_name,
        "statusCode": row.try_get::<i32,_>("status_code")?, "currency": currency,
        "amount": amount, "convertedAmount": converted, "billingStatus": row.try_get::<Option<String>,_>("billing_status")?,
        "details": row.try_get::<Option<Value>,_>("billing_details")?
    }))
}
