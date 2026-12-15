//! FX and billing dashboard query services.

use std::collections::BTreeMap;
use std::str::FromStr;

use axum::http::StatusCode;
use chrono::{Duration, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::billing::fx::RateSnapshot;
use crate::billing::fx_history;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::database_api_error;

/// Source currency for a reference rate.
#[derive(Debug, Deserialize)]
pub(crate) struct FxQuery {
    /// Original currency of the model price.
    pub currency: String,
}

/// Computes `/api/v1/billing/fx` payload for HTTP and WebSocket channels.
pub(crate) async fn query_fx_value(state: &AppState, query: &FxQuery) -> Result<Value, ApiError> {
    if query.currency.len() != 3 || !query.currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let Some(target) = state.config.billing.display_currency.as_deref() else {
        return Ok(json!({ "target": null, "rate": null }));
    };
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "billing_unavailable",
        ));
    };
    let raw: Option<Value> =
        match sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(pool)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(database_api_error(&error.into())),
        };
    let snapshot: Option<RateSnapshot> = match raw.map(serde_json::from_value).transpose() {
        Ok(value) => value,
        Err(error) => return Err(database_api_error(&error.into())),
    };
    let rate = if query.currency == target {
        Some(Decimal::ONE)
    } else {
        snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.rate_for(&query.currency, target))
    };
    let date = snapshot
        .as_ref()
        .and_then(|snapshot| {
            snapshot
                .rates
                .iter()
                .find(|item| item.base == query.currency && item.quote == target)
        })
        .map(|item| item.date);
    Ok(json!({"target":target,"rate":rate.map(|value| value.to_string()),"date":date}))
}

/// Filters matching the telemetry overview and its visible request rows.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DashboardQuery {
    /// Optional project identity.
    #[serde(default, alias = "project_id")]
    pub project_id: Option<String>,
    /// Optional provider identity.
    #[serde(default, alias = "provider_id")]
    pub provider_id: Option<String>,
    /// Optional client-selected display currency override.
    #[serde(default, alias = "display_currency")]
    pub display_currency: Option<String>,
    /// Identifiers of the visible recent attempts.
    #[serde(default, alias = "request_uids")]
    pub request_uids: Vec<Uuid>,
}

/// Computes `/api/v1/stats/billing` payload for HTTP and WebSocket channels.
pub(crate) async fn query_billing_dashboard_value(
    state: &AppState,
    query: &DashboardQuery,
) -> Result<Value, ApiError> {
    let invalid_currency = query
        .display_currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|c| c.len() != 3 || !c.bytes().all(|b| b.is_ascii_uppercase()));
    if invalid_currency
        || query.request_uids.len() > 50
        || [&query.project_id, &query.provider_id]
            .into_iter()
            .flatten()
            .any(|value| value.contains('\0') || value.len() > 128)
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "billing_unavailable",
        ));
    };
    build_dashboard(pool, state, query)
        .await
        .map_err(|error| database_api_error(&error))
}

/// Per-day original-currency amounts and count of unpriced attempts.
#[derive(Default)]
struct DashboardDay {
    /// Known amounts in their original currencies.
    amounts: BTreeMap<String, Decimal>,
    /// Attempts without a known amount.
    unpriced: i64,
}

/// Serializes original-currency amounts without floating-point conversion.
fn amount_list(amounts: &BTreeMap<String, Decimal>) -> Vec<Value> {
    amounts
        .iter()
        .map(|(currency, amount)| json!({"currency": currency, "amount": amount.to_string()}))
        .collect()
}

/// Reads cost totals and requested rows from a single database snapshot.
#[allow(clippy::too_many_lines)]
async fn build_dashboard(
    pool: &PgPool,
    state: &AppState,
    query: &DashboardQuery,
) -> Result<Value, anyhow::Error> {
    let offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
    let today = crate::db::local_stat_date(Utc::now(), offset);
    let first_day = today - Duration::days(364);
    let start = first_day
        .and_hms_opt(0, 0, 0)
        .and_then(|date| {
            FixedOffset::east_opt(offset).and_then(|tz| date.and_local_timezone(tz).single())
        })
        .ok_or_else(|| anyhow::anyhow!("invalid statistics date or timezone"))?
        .to_utc();
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows = sqlx::query(
        "SELECT (created_at AT TIME ZONE 'UTC' + make_interval(secs => $4::int))::date AS day, \
         billing_currency, (sum(billing_amount) FILTER (WHERE billing_currency IS NOT NULL))::text AS amount, \
         count(*) FILTER (WHERE billing_amount IS NULL OR billing_currency IS NULL) AS unpriced \
         FROM request_logs WHERE created_at >= $1 \
         AND ($2::text IS NULL OR project_id=$2) AND ($3::text IS NULL OR provider_id=$3) \
         GROUP BY day, billing_currency ORDER BY day, billing_currency",
    )
    .bind(start)
    .bind(&query.project_id)
    .bind(&query.provider_id)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let recent = sqlx::query(
        "SELECT request_uid, created_at, billing_currency, billing_amount::text AS amount, billing_status \
         FROM request_logs WHERE request_uid = ANY($1) \
         AND ($2::text IS NULL OR project_id=$2) AND ($3::text IS NULL OR provider_id=$3)",
    )
    .bind(&query.request_uids)
    .bind(&query.project_id)
    .bind(&query.provider_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut daily: BTreeMap<NaiveDate, DashboardDay> = BTreeMap::new();
    let mut totals: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut unpriced = 0_i64;
    for row in rows {
        let day = daily.entry(row.try_get("day")?).or_default();
        let count: i64 = row.try_get("unpriced")?;
        day.unpriced += count;
        unpriced += count;
        let currency: Option<String> = row.try_get("billing_currency")?;
        let amount: Option<String> = row.try_get("amount")?;
        if let Some(amount) = amount {
            let currency = currency.ok_or_else(|| anyhow::anyhow!("priced row has no currency"))?;
            let amount = Decimal::from_str(&amount)?;
            day.amounts.insert(currency.clone(), amount);
            let sum = totals.entry(currency).or_default();
            *sum = sum
                .checked_add(amount)
                .ok_or_else(|| anyhow::anyhow!("billing total overflow"))?;
        }
    }
    let display = query
        .display_currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(state.config.billing.display_currency.as_deref());
    let history = if display.is_some() && !totals.is_empty() {
        fx_history::load(pool, first_day, today).await?
    } else {
        fx_history::History::default()
    };
    let wall_currency = display.or_else(|| {
        (totals.len() == 1)
            .then(|| totals.keys().next().map(String::as_str))
            .flatten()
    });
    let mut missing_fx_days = 0u64;
    let mut converted_total = Some(Decimal::ZERO);
    let days: Vec<Value> = daily
        .iter()
        .map(|(date, day)| {
            let converted = wall_currency
                .and_then(|currency| history.convert_totals(&day.amounts, currency, *date));
            if display.is_some() && !day.amounts.is_empty() {
                if let Some(value) = converted {
                    converted_total = converted_total.and_then(|sum| sum.checked_add(value));
                } else {
                    missing_fx_days += 1;
                }
            }
            json!({"date": date, "totals": amount_list(&day.amounts), "unpriced": day.unpriced, "wallAmount": converted.map(|value| value.to_string())})
        })
        .collect();
    let converted = if display.is_some() && !totals.is_empty() && missing_fx_days == 0 {
        converted_total
    } else {
        None
    };
    if missing_fx_days > 0 {
        fx_history::backfill(
            state,
            first_day,
            today.min(Utc::now().date_naive()),
            display.into_iter().map(str::to_owned).collect(),
        );
    }
    let approximate =
        wall_currency.is_some_and(|currency| totals.keys().any(|base| base != currency));
    let recent_history = if display.is_some() {
        fx_history::load_for_log_rows(pool, &recent, offset).await?
    } else {
        fx_history::History::default()
    };
    let items: Vec<Value> = recent
        .into_iter()
        .map(|row| {
            let currency: Option<String> = row.try_get("billing_currency")?;
            let amount: Option<String> = row.try_get("amount")?;
            let converted = match (&currency, &amount, display) {
                (Some(currency), Some(amount), Some(target)) => {
                    let day = crate::db::local_stat_date(row.try_get("created_at")?, offset);
                    recent_history
                        .convert_amount(Decimal::from_str(amount)?, currency, target, day)
                        .map(|value| value.to_string())
                }
                _ => None,
            };
            Ok(json!({
                "requestUid": row.try_get::<Uuid,_>("request_uid")?,
                "currency": currency, "amount": amount, "convertedAmount": converted,
                "billingStatus": row.try_get::<Option<String>,_>("billing_status")?
            }))
        })
        .collect::<Result<_, anyhow::Error>>()?;
    Ok(json!({
        "today": today, "totals": amount_list(&totals), "unpriced": unpriced, "days": days, "items": items,
        "displayCurrency": display, "convertedTotal": converted.map(|value| value.to_string()),
        "wallCurrency": wall_currency, "wallApproximate": approximate, "fxMissingDays": missing_fx_days
    }))
}
