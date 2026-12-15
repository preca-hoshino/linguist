//! Historical daily reference FX rates and date-aware conversions.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use sqlx::{PgPool, Row};
use tracing::warn;

use crate::state::AppState;

/// Daily USD-pivot rates keyed by quote currency and observation date.
#[derive(Debug, Default)]
pub struct History {
    /// Each stored rate is the quote currency units per one USD.
    rates: BTreeMap<String, BTreeMap<NaiveDate, Decimal>>,
}

impl History {
    /// Returns the most recent published USD-pivot rate at or before a day, up to seven days old.
    #[must_use]
    pub fn pivot_rate(&self, currency: &str, day: NaiveDate) -> Option<(Decimal, NaiveDate)> {
        if currency == "USD" {
            return Some((Decimal::ONE, day));
        }
        let (date, rate) = self.rates.get(currency)?.range(..=day).next_back()?;
        (day.signed_duration_since(*date).num_days() <= 7).then_some((*rate, *date))
    }

    /// Converts units of `base` to `quote` on a day, returning actual publication dates.
    #[must_use]
    pub fn rate_for(
        &self,
        base: &str,
        quote: &str,
        day: NaiveDate,
    ) -> Option<(Decimal, NaiveDate, NaiveDate)> {
        if base == quote {
            return Some((Decimal::ONE, day, day));
        }
        let (denominator, base_date) = self.pivot_rate(base, day)?;
        let (numerator, quote_date) = self.pivot_rate(quote, day)?;
        Some((numerator.checked_div(denominator)?, base_date, quote_date))
    }

    /// Converts one original amount using the reference rate for its billing day.
    #[must_use]
    pub fn convert_amount(
        &self,
        amount: Decimal,
        base: &str,
        quote: &str,
        day: NaiveDate,
    ) -> Option<Decimal> {
        let (rate, _, _) = self.rate_for(base, quote, day)?;
        amount.checked_mul(rate)
    }

    /// Converts all per-currency totals or reports missing currency rates without fabricating zeros.
    #[must_use]
    pub fn convert_totals(
        &self,
        totals: &BTreeMap<String, Decimal>,
        quote: &str,
        day: NaiveDate,
    ) -> Option<Decimal> {
        totals
            .iter()
            .try_fold(Decimal::ZERO, |sum, (base, amount)| {
                sum.checked_add(self.convert_amount(*amount, base, quote, day)?)
            })
    }
}

/// Loads daily data including the seven days preceding the requested period.
pub async fn load(pool: &PgPool, start: NaiveDate, end: NaiveDate) -> Result<History> {
    let rows = sqlx::query_as("SELECT rate_date, quote_currency, rate FROM billing_fx_daily WHERE source = 'frankfurter' AND base_currency = 'USD' AND rate_date >= $1 AND rate_date <= $2")
        .bind(start.checked_sub_days(chrono::Days::new(7)).unwrap_or(NaiveDate::MIN))
        .bind(end)
        .fetch_all(pool)
        .await?;
    Ok(from_rows(rows))
}

/// Loads rates only for the billing dates of a page of request log rows and their lookback days.
pub async fn load_for_log_rows(
    pool: &PgPool,
    rows: &[sqlx::postgres::PgRow],
    offset_secs: i32,
) -> Result<History> {
    if rows.is_empty() {
        return Ok(History::default());
    }
    let mut dates = BTreeSet::new();
    for row in rows {
        let day = crate::db::local_stat_date(row.try_get("created_at")?, offset_secs);
        dates.extend((0..=7).filter_map(|i| day.checked_sub_days(chrono::Days::new(i))));
    }
    let rows = sqlx::query_as("SELECT rate_date, quote_currency, rate FROM billing_fx_daily WHERE source = 'frankfurter' AND base_currency = 'USD' AND rate_date = ANY($1)")
        .bind(dates.into_iter().collect::<Vec<_>>())
        .fetch_all(pool)
        .await?;
    Ok(from_rows(rows))
}

/// Indexes database observations for date-based lookup.
fn from_rows(rows: Vec<(NaiveDate, String, Decimal)>) -> History {
    let mut history = History::default();
    for (day, quote, rate) in rows {
        history
            .rates
            .entry(quote.trim().to_owned())
            .or_default()
            .insert(day, rate);
    }
    history
}

/// Decoded upstream rate preserving the JSON decimal token.
#[derive(Deserialize)]
struct RemoteRate<'a> {
    /// Publication date.
    date: NaiveDate,
    /// Base code.
    base: String,
    /// Quote code.
    quote: String,
    /// Exact numeric token.
    #[serde(borrow)]
    rate: &'a serde_json::value::RawValue,
}

/// Imports USD-based rows from the previously persisted latest snapshot when possible.
async fn import_snapshot(pool: &PgPool) -> Result<()> {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(pool)
            .await?;
    let Some(snapshot) = raw
        .map(serde_json::from_value::<super::fx::RateSnapshot>)
        .transpose()?
    else {
        return Ok(());
    };
    for rate in snapshot.rates {
        let value = Decimal::from_str(&rate.rate)?;
        if value <= Decimal::ZERO {
            continue;
        }
        let (quote, value) = if rate.base == "USD" {
            (rate.quote, value)
        } else if rate.quote == "USD" {
            let Some(inverse) = Decimal::ONE.checked_div(value) else {
                continue;
            };
            (rate.base, inverse)
        } else {
            continue;
        };
        sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate, fetched_at) VALUES ('frankfurter', $1, 'USD', $2, $3, $4) ON CONFLICT DO NOTHING")
            .bind(rate.date).bind(quote).bind(value).bind(rate.fetched_at).execute(pool).await?;
    }
    Ok(())
}

/// Fetches a bounded time series in the background, preserving observation dates.
async fn refresh(
    pool: &PgPool,
    client: &reqwest::Client,
    start: NaiveDate,
    end: NaiveDate,
    extra: &[String],
) -> Result<()> {
    let mut quotes = BTreeSet::from([
        "CNY".to_string(),
        "EUR".to_string(),
        "GBP".to_string(),
        "JPY".to_string(),
        "HKD".to_string(),
        "SGD".to_string(),
        "KRW".to_string(),
    ]);
    let currencies: Vec<String> = sqlx::query_scalar("SELECT DISTINCT billing_currency FROM request_logs WHERE billing_currency IS NOT NULL UNION SELECT DISTINCT currency FROM daily_mcp_cost_stats")
        .fetch_all(pool).await?;
    quotes.extend(
        currencies
            .into_iter()
            .filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())),
    );
    quotes.extend(
        extra
            .iter()
            .filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()))
            .cloned(),
    );
    quotes.remove("USD");
    // Requests are independent, so one unsupported currency cannot block other pairs.
    for quote in quotes {
        if let Err(error) = refresh_pair(pool, client, start, end, &quote).await {
            warn!(%quote, %error, "FX history pair refresh failed");
        }
    }
    Ok(())
}

/// Fetches and validates all observations for one currency, then commits atomically.
async fn refresh_pair(
    pool: &PgPool,
    client: &reqwest::Client,
    start: NaiveDate,
    end: NaiveDate,
    quote: &str,
) -> Result<()> {
    let body = client
        .get("https://api.frankfurter.dev/v2/rates")
        .query(&[
            ("base", "USD"),
            ("quotes", quote),
            ("from", &start.to_string()),
            ("to", &end.to_string()),
        ])
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await
        .context("read FX history")?;
    let rows: Vec<RemoteRate<'_>> = serde_json::from_str(&body).context("invalid FX history")?;
    let mut tx = pool.begin().await?;
    for row in rows {
        ensure!(
            row.base == "USD" && row.quote == quote && row.date >= start && row.date <= end,
            "unexpected FX history result"
        );
        let rate = Decimal::from_str(row.rate.get())?;
        ensure!(rate > Decimal::ZERO, "invalid FX history rate");
        sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate, fetched_at) VALUES ('frankfurter', $1, 'USD', $2, $3, NOW()) ON CONFLICT (source, rate_date, base_currency, quote_currency) DO UPDATE SET rate = EXCLUDED.rate, fetched_at = EXCLUDED.fetched_at")
            .bind(row.date).bind(quote).bind(rate).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Starts the isolated daily history collector. Requests never wait on the upstream API.
pub fn start(state: &AppState) {
    let Some(pool) = state.db_pool.clone() else {
        return;
    };
    let client = state.http_client.clone();
    let realtime = state.realtime.clone();
    let extra = state
        .config
        .billing
        .display_currency
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    tokio::spawn(async move {
        if let Err(error) = import_snapshot(&pool).await {
            warn!(%error, "failed to import FX snapshot");
        }
        loop {
            let today = Utc::now().date_naive();
            match refresh(
                &pool,
                &client,
                today - chrono::Duration::days(97),
                today,
                &extra,
            )
            .await
            {
                Ok(()) => realtime.emit(crate::realtime::RealtimeSignal::BillingFxUpdated),
                Err(error) => warn!(%error, "failed to refresh FX history"),
            }
            tokio::time::sleep(Duration::from_hours(24)).await;
        }
    });
}

/// Starts an asynchronous backfill for an explicitly requested older interval.
pub fn backfill(state: &AppState, from: NaiveDate, to: NaiveDate, extra: Vec<String>) {
    static LAST_TRIGGER: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, DateTime<Utc>>>,
    > = std::sync::OnceLock::new();
    if from > to
        || from < NaiveDate::MIN + chrono::Duration::days(7)
        || (to - from).num_days() > 370
    {
        return;
    }
    let key = format!("{from}:{to}:{}", extra.join(","));
    let now = Utc::now();
    let mut last = LAST_TRIGGER
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    last.retain(|_, time| now.signed_duration_since(*time).num_minutes() < 10);
    if last.contains_key(&key) || last.len() >= 64 {
        return;
    }
    last.insert(key, now);
    drop(last);
    let Some(pool) = state.db_pool.clone() else {
        return;
    };
    let client = state.http_client.clone();
    let realtime = state.realtime.clone();
    tokio::spawn(async move {
        if let Err(error) =
            refresh(&pool, &client, from - chrono::Duration::days(7), to, &extra).await
        {
            warn!(%error, "failed to backfill FX history");
        } else {
            realtime.emit(crate::realtime::RealtimeSignal::BillingFxUpdated);
        }
    });
}

/// Latest fetch timestamp for the requested USD-pivot currencies and range.
pub async fn last_updated(
    pool: &PgPool,
    base: &str,
    quote: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT max(fetched_at) FROM billing_fx_daily WHERE source = 'frankfurter' AND base_currency = 'USD' AND quote_currency IN ($1, $2) AND rate_date >= $3 AND rate_date <= $4",
    )
    .bind(base)
    .bind(quote)
    .bind(from - chrono::Duration::days(7))
    .bind(to)
    .fetch_one(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn converts_on_observation_day_with_weekend_fallback_and_no_future_rates() {
        let friday = NaiveDate::from_ymd_opt(2026, 1, 9).unwrap();
        let monday = NaiveDate::from_ymd_opt(2026, 1, 12).unwrap();
        let mut history = History::default();
        history.rates.insert(
            "CNY".into(),
            BTreeMap::from([(friday, Decimal::from(7)), (monday, Decimal::from(8))]),
        );
        history
            .rates
            .insert("EUR".into(), BTreeMap::from([(friday, Decimal::new(9, 1))]));
        let saturday = friday + chrono::Duration::days(1);
        assert_eq!(
            history.rate_for("USD", "CNY", saturday).unwrap().0,
            Decimal::from(7)
        );
        assert_eq!(
            history.rate_for("USD", "CNY", monday).unwrap().0,
            Decimal::from(8)
        );
        assert!(
            history
                .rate_for("USD", "CNY", friday - chrono::Duration::days(1))
                .is_none()
        );
        assert!(
            history
                .rate_for("USD", "EUR", friday + chrono::Duration::days(8))
                .is_none()
        );
        assert_eq!(history.rate_for("EUR", "CNY", saturday).unwrap().1, friday);
        assert_eq!(
            history.rate_for("CNY", "CNY", saturday).unwrap().0,
            Decimal::ONE
        );
        let totals = BTreeMap::from([
            ("USD".to_string(), Decimal::from(2)),
            ("EUR".to_string(), Decimal::new(9, 1)),
        ]);
        assert_eq!(
            history.convert_totals(&totals, "CNY", saturday),
            Some(Decimal::from(21))
        );
        let incomplete = BTreeMap::from([
            ("USD".to_string(), Decimal::ONE),
            ("JPY".to_string(), Decimal::ONE),
        ]);
        assert_eq!(history.convert_totals(&incomplete, "CNY", saturday), None);
    }
}
