//! Background exchange-rate refresh with a shared PostgreSQL snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use arc_swap::ArcSwap;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use tracing::warn;

use crate::catalog::RuntimeCatalog;
use crate::state::AppState;

/// One reference exchange rate, in units of quote currency per base unit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rate {
    /// Base currency.
    pub base: String,
    /// Quote currency.
    pub quote: String,
    /// Published observation date.
    pub date: NaiveDate,
    /// Exact decimal exchange rate.
    pub rate: String,
    /// Time this pair was successfully retrieved.
    pub fetched_at: DateTime<Utc>,
}

/// Most recently retrieved rates for one display currency.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateSnapshot {
    /// Target display currency.
    pub target: String,
    /// UTC retrieval time.
    pub fetched_at: DateTime<Utc>,
    /// Successful currency-pair results.
    pub rates: Vec<Rate>,
}

impl RateSnapshot {
    /// Finds a usable, non-stale direct rate where `rate.base == base && rate.quote == quote`.
    fn direct_rate(&self, base: &str, quote: &str) -> Option<Decimal> {
        let now = Utc::now();
        if now.signed_duration_since(self.fetched_at).num_hours() > 72 {
            return None;
        }
        self.rates
            .iter()
            .find(|rate| {
                rate.base == base
                    && rate.quote == quote
                    && now.signed_duration_since(rate.fetched_at).num_hours() <= 72
                    && now.date_naive().signed_duration_since(rate.date).num_days() <= 7
            })
            .and_then(|rate| Decimal::from_str(&rate.rate).ok())
            .filter(|rate| *rate > Decimal::ZERO)
    }

    /// Finds a usable, non-stale rate for a currency, triangulating via `self.target` when needed.
    #[must_use]
    pub fn rate_for(&self, base: &str, target: &str) -> Option<Decimal> {
        if base == target {
            return Some(Decimal::ONE);
        }
        if self.target == target {
            return self.direct_rate(base, target);
        }
        let base_to_pivot = if base == self.target {
            Some(Decimal::ONE)
        } else {
            self.direct_rate(base, &self.target)
        }?;
        let target_to_pivot = self.direct_rate(target, &self.target)?;
        base_to_pivot
            .checked_div(target_to_pivot)
            .filter(|rate| *rate > Decimal::ZERO)
    }
}

/// Starts an isolated periodic refresh when a display currency is configured.
pub fn start(state: &AppState) {
    let Some(target) = state.config.billing.display_currency.clone() else {
        return;
    };
    let Some(pool) = state.db_pool.clone() else {
        return;
    };
    if target.len() != 3 || !target.bytes().all(|byte| byte.is_ascii_uppercase()) {
        warn!("invalid billing display currency; FX refresh disabled");
        return;
    }

    let client = state.http_client.clone();
    let catalog = Arc::clone(&state.catalog);
    let realtime = Arc::clone(&state.realtime);
    tokio::spawn(async move {
        loop {
            match refresh(&pool, &client, &catalog, &target).await {
                Ok(()) => realtime.emit(crate::realtime::RealtimeSignal::BillingFxUpdated),
                Err(error) => warn!(%error, "failed to refresh billing reference rates"),
            }
            tokio::time::sleep(Duration::from_hours(6)).await;
        }
    });
}

/// Triggers an asynchronous reference-rate warmup after catalog edits.
pub fn refresh_after_catalog_change(state: &AppState) {
    let Some(target) = state.config.billing.display_currency.clone() else {
        return;
    };
    if target.len() != 3 || !target.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return;
    }
    let Some(pool) = state.db_pool.clone() else {
        return;
    };
    let client = state.http_client.clone();
    let catalog = Arc::clone(&state.catalog);
    let realtime = Arc::clone(&state.realtime);
    tokio::spawn(async move {
        match refresh(&pool, &client, &catalog, &target).await {
            Ok(()) => realtime.emit(crate::realtime::RealtimeSignal::BillingFxUpdated),
            Err(error) => {
                warn!(%error, "failed to refresh billing reference rates after catalog change");
            }
        }
    });
}

/// Triggers an asynchronous reference-rate refresh for an explicit display currency when needed,
/// throttled to at most once every 5 minutes per target currency.
pub fn refresh_for_display_currency(state: &AppState, target: &str) {
    static LAST_TRIGGER: std::sync::OnceLock<std::sync::Mutex<BTreeMap<String, DateTime<Utc>>>> =
        std::sync::OnceLock::new();

    if target.len() != 3 || !target.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return;
    }
    let now = Utc::now();
    {
        let mut guard = LAST_TRIGGER
            .get_or_init(|| std::sync::Mutex::new(BTreeMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .get(target)
            .is_some_and(|prev| now.signed_duration_since(*prev).num_seconds() < 300)
        {
            return;
        }
        guard.insert(target.to_owned(), now);
    }
    let Some(pool) = state.db_pool.clone() else {
        return;
    };
    let client = state.http_client.clone();
    let catalog = Arc::clone(&state.catalog);
    let realtime = Arc::clone(&state.realtime);
    let target = target.to_owned();
    tokio::spawn(async move {
        match refresh(&pool, &client, &catalog, &target).await {
            Ok(()) => realtime.emit(crate::realtime::RealtimeSignal::BillingFxUpdated),
            Err(error) => {
                warn!(%error, %target, "failed to refresh billing reference rates for display currency");
            }
        }
    });
}

/// Refreshes all currencies declared in catalog `meta` or recorded in `request_logs`.
async fn refresh(
    pool: &PgPool,
    client: &reqwest::Client,
    catalog: &ArcSwap<RuntimeCatalog>,
    target: &str,
) -> Result<()> {
    let mut bases: BTreeSet<String> = catalog.load().declared_currencies();
    for common in ["USD", "CNY", "EUR", "GBP", "JPY", "HKD", "SGD", "KRW"] {
        bases.insert(common.to_owned());
    }
    let used: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT billing_currency FROM request_logs WHERE billing_currency IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    bases.extend(used);
    bases.remove(target);

    let previous: Option<Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(pool)
            .await?;
    let previous: Option<RateSnapshot> = previous.map(serde_json::from_value).transpose()?;
    let mut rates = Vec::new();
    for base in bases {
        if base.len() != 3 || !base.bytes().all(|byte| byte.is_ascii_uppercase()) {
            warn!(currency = %base, "ignoring invalid currency in billing data");
            continue;
        }
        match fetch_rate(client, &base, target).await {
            Ok(rate) => rates.push(rate),
            Err(error) => {
                warn!(%base, %error, "failed to refresh currency pair");
                if let Some(rate) = previous.as_ref().and_then(|snapshot| {
                    snapshot
                        .rates
                        .iter()
                        .find(|rate| rate.base == base && rate.quote == target)
                }) {
                    rates.push(rate.clone());
                }
            }
        }
    }

    let snapshot = RateSnapshot {
        target: target.to_owned(),
        fetched_at: Utc::now(),
        rates,
    };
    let mut tx = pool.begin().await?;
    let latest: Option<Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
    let latest: Option<RateSnapshot> = latest.map(serde_json::from_value).transpose()?;
    let mut merged = snapshot;
    if let Some(existing) = latest.filter(|existing| existing.target == target) {
        for rate in existing.rates {
            if let Some(current) = merged
                .rates
                .iter_mut()
                .find(|current| current.base == rate.base && current.quote == rate.quote)
            {
                if rate.fetched_at > current.fetched_at {
                    *current = rate;
                }
            } else {
                merged.rates.push(rate);
            }
        }
    }
    sqlx::query("UPDATE catalog_state SET billing_fx_rates = $1 WHERE singleton")
        .bind(serde_json::to_value(merged)?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Raw JSON response item from the Frankfurter rates API.
#[derive(Debug, Deserialize)]
struct FrankfurterRateItem<'a> {
    /// Base currency code.
    base: String,
    /// Quote currency code.
    quote: String,
    /// Observation date (`YYYY-MM-DD`).
    date: String,
    /// Raw JSON numeric token preserved without `f64` rounding.
    #[serde(borrow)]
    rate: &'a serde_json::value::RawValue,
}

/// Parses and validates a single Frankfurter exchange-rate response payload.
fn parse_rate_response(raw_body: &str, base: &str, target: &str) -> Result<Rate> {
    let items: Vec<FrankfurterRateItem<'_>> =
        serde_json::from_str(raw_body).context("invalid exchange rate JSON")?;
    let item = items.into_iter().next().context("missing exchange rate")?;
    ensure!(item.base == base, "unexpected rate base");
    ensure!(item.quote == target, "unexpected rate quote");
    let rate = item.rate.get().trim().to_owned();
    ensure!(
        Decimal::from_str(&rate)? > Decimal::ZERO,
        "invalid exchange rate"
    );
    let date = NaiveDate::parse_from_str(&item.date, "%Y-%m-%d")?;
    Ok(Rate {
        base: base.to_owned(),
        quote: target.to_owned(),
        date,
        rate,
        fetched_at: Utc::now(),
    })
}

/// Fetches and validates one currency pair.
async fn fetch_rate(client: &reqwest::Client, base: &str, target: &str) -> Result<Rate> {
    let raw_body = client
        .get("https://api.frankfurter.dev/v2/rates")
        .query(&[("base", base), ("quotes", target)])
        .timeout(Duration::from_secs(10))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse_rate_response(&raw_body, base, target)
}

/// Converts an entire set of original-currency totals, refusing partial totals.
#[must_use]
pub fn convert_totals(
    totals: &BTreeMap<String, Decimal>,
    target: &str,
    snapshot: Option<&RateSnapshot>,
) -> Option<Decimal> {
    totals
        .iter()
        .try_fold(Decimal::ZERO, |sum, (currency, amount)| {
            let rate = if currency == target {
                Some(Decimal::ONE)
            } else {
                snapshot.and_then(|snapshot| snapshot.rate_for(currency, target))
            }?;
            sum.checked_add(amount.checked_mul(rate)?)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_for_supports_direct_and_triangulated_conversion() -> Result<()> {
        let now = Utc::now();
        let today = now.date_naive();
        let snapshot = RateSnapshot {
            target: "CNY".to_owned(),
            fetched_at: now,
            rates: vec![
                Rate {
                    base: "USD".to_owned(),
                    quote: "CNY".to_owned(),
                    date: today,
                    rate: "7.20".to_owned(),
                    fetched_at: now,
                },
                Rate {
                    base: "EUR".to_owned(),
                    quote: "CNY".to_owned(),
                    date: today,
                    rate: "7.92".to_owned(),
                    fetched_at: now,
                },
            ],
        };

        assert_eq!(snapshot.rate_for("CNY", "CNY"), Some(Decimal::ONE));
        assert_eq!(
            snapshot.rate_for("USD", "CNY"),
            Some(Decimal::from_str("7.20")?)
        );
        assert_eq!(
            snapshot.rate_for("EUR", "USD"),
            Some(Decimal::from_str("1.1")?)
        );
        let cny_to_usd = snapshot
            .rate_for("CNY", "USD")
            .context("missing triangulated CNY->USD rate")?;
        assert!(
            (cny_to_usd * Decimal::from_str("7.20")? - Decimal::ONE).abs()
                < Decimal::from_str("0.0001")?
        );
        Ok(())
    }
}
