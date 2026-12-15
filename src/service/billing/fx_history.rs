//! Date-range FX history query service.

use axum::http::StatusCode;
use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::billing::fx_history;
use crate::service::api_error::ApiError;
use crate::state::AppState;

/// Query for a historical exchange-rate chart.
#[derive(Debug, Deserialize)]
pub(crate) struct FxHistoryQuery {
    /// Source currency.
    pub base: String,
    /// Target currency.
    pub quote: String,
    /// Inclusive first calendar date.
    pub from: NaiveDate,
    /// Inclusive final calendar date.
    pub to: NaiveDate,
}

/// Loads daily reference points without waiting for the remote provider.
pub(crate) async fn query_history(
    state: &AppState,
    query: &FxHistoryQuery,
) -> Result<Value, ApiError> {
    let valid_code = |code: &str| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    let today = Utc::now().date_naive();
    if !valid_code(&query.base)
        || !valid_code(&query.quote)
        || query.to < query.from
        || (query.to - query.from).num_days() > 370
        || query.to > today + Duration::days(1)
        || query.from < NaiveDate::from_ymd_opt(1900, 1, 1).unwrap_or(NaiveDate::MIN)
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let pool = state
        .db_pool
        .as_ref()
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "billing_unavailable"))?;
    let history = fx_history::load(pool, query.from, query.to)
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let updated = fx_history::last_updated(pool, &query.base, &query.quote, query.from, query.to)
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let mut points = Vec::new();
    let mut day = query.from;
    let mut missing = 0;
    while day <= query.to {
        let observation = history.rate_for(&query.base, &query.quote, day);
        if observation.is_none() {
            missing += 1;
        }
        points.push(json!({
            "date": day,
            "rate": observation.map(|(rate, _, _)| rate.to_string()),
            "baseDate": observation.map(|(_, date, _)| date),
            "quoteDate": observation.map(|(_, _, date)| date),
        }));
        day += Duration::days(1);
    }
    if missing > 0 && query.from <= today {
        fx_history::backfill(
            state,
            query.from,
            query.to.min(today),
            vec![query.base.clone(), query.quote.clone()],
        );
    }
    Ok(
        json!({ "base": query.base, "quote": query.quote, "source": "frankfurter", "updatedAt": updated, "missingDays": missing, "points": points }),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::catalog::RuntimeCatalog;
    use crate::config::{AppConfig, MetricsConfig, ScriptEngineConfig};
    use crate::metrics_cache::MetricsCache;
    use crate::script_engine::ScriptEngine;
    use arc_swap::ArcSwap;
    use std::sync::Arc;

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn fx_history_query_returns_publication_dates_and_rejects_invalid_ranges(
        pool: sqlx::PgPool,
    ) -> anyhow::Result<()> {
        sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate) VALUES ('frankfurter', '2026-01-09', 'USD', 'CNY', 7), ('frankfurter', '2026-01-12', 'USD', 'CNY', 8)").execute(&pool).await?;
        let state = AppState::new(
            AppConfig::default(),
            Arc::new(ArcSwap::from_pointee(RuntimeCatalog::new(
                vec![],
                vec![],
                vec![],
            ))),
            MetricsCache::new(&MetricsConfig::default()),
            ScriptEngine::new(ScriptEngineConfig::default()),
            Some(pool),
            None,
        )?;
        let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
        let query = FxHistoryQuery {
            base: "USD".into(),
            quote: "CNY".into(),
            from: date(10),
            to: date(12),
        };
        let result = query_history(&state, &query)
            .await
            .map_err(|error| anyhow::anyhow!(error.code))?;
        assert_eq!(result["missingDays"], 0);
        assert_eq!(result["points"][0]["rate"], "7");
        assert_eq!(result["points"][0]["quoteDate"], "2026-01-09");
        assert_eq!(result["points"][2]["rate"], "8");
        assert!(result["updatedAt"].is_string());
        let invalid = FxHistoryQuery {
            base: "usd".into(),
            ..query
        };
        assert_eq!(
            query_history(&state, &invalid).await.unwrap_err().status,
            StatusCode::BAD_REQUEST
        );
        Ok(())
    }
}
