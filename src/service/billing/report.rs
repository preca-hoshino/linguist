//! Date-bounded original-currency billing reports.

use std::collections::BTreeMap;
use std::str::FromStr;

use axum::http::StatusCode;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};

use crate::billing::fx_history::{self, History};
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
    let tz_offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
    let predicate = "created_at >= $1 AND created_at < $2 AND ($3::text IS NULL OR project_id=$3) AND ($4::text IS NULL OR provider_id=$4) AND ($5::text IS NULL OR model_id=$5)";
    let priced = "billing_amount IS NOT NULL AND billing_currency IS NOT NULL";
    let totals_sql = format!(
        "SELECT billing_currency, SUM(billing_amount)::text AS amount, COUNT(*) AS count FROM request_logs WHERE {predicate} AND {priced} GROUP BY billing_currency ORDER BY billing_currency"
    );
    let daily_sql = format!(
        "SELECT (created_at AT TIME ZONE 'UTC' + make_interval(secs => $6::int))::date AS day, billing_currency, SUM(billing_amount)::text AS amount FROM request_logs WHERE {predicate} AND {priced} GROUP BY day, billing_currency ORDER BY day, billing_currency"
    );
    let counts_sql = format!(
        "SELECT COUNT(*) FILTER (WHERE NOT ({priced})) AS unpriced, COUNT(*) AS attempts FROM request_logs WHERE {predicate}"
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
        .bind(tz_offset)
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
    tx.commit().await?;
    let mut summaries = Vec::new();
    for row in totals {
        summaries.push(json!({ "currency": row.try_get::<String,_>("billing_currency")?, "amount": row.try_get::<String,_>("amount")?, "count": row.try_get::<i64,_>("count")? }));
    }
    let display = state.config.billing.display_currency.as_deref();
    let history = if display.is_some() && !daily.is_empty() {
        fx_history::load(pool, q.from, q.to).await?
    } else {
        History::default()
    };
    let mut grouped: BTreeMap<NaiveDate, BTreeMap<String, Decimal>> = BTreeMap::new();
    let mut raw_daily = Vec::with_capacity(daily.len());
    for row in daily {
        let date: NaiveDate = row.try_get("day")?;
        let currency: String = row.try_get("billing_currency")?;
        let amount: String = row.try_get("amount")?;
        grouped
            .entry(date)
            .or_default()
            .insert(currency.clone(), Decimal::from_str(&amount)?);
        raw_daily.push(json!({ "date": date, "currency": currency, "amount": amount }));
    }
    let mut converted_total = display
        .filter(|_| !grouped.is_empty())
        .map(|_| Decimal::ZERO);
    let mut missing_days = 0;
    let mut daily_converted = BTreeMap::new();
    for (date, amounts) in grouped {
        let converted = display.and_then(|target| history.convert_totals(&amounts, target, date));
        if display.is_some() && converted.is_none() {
            missing_days += 1;
        }
        converted_total = converted_total.and_then(|total| total.checked_add(converted?));
        daily_converted.insert(date, converted.map(|value| value.to_string()));
    }
    if missing_days > 0 {
        fx_history::backfill(
            state,
            q.from,
            q.to.min(Utc::now().date_naive()),
            display.into_iter().map(str::to_owned).collect(),
        );
    }
    let catalog = state.catalog.load();
    let has_next = rows.len() > 50;
    let items: Vec<Value> = rows
        .iter()
        .take(50)
        .map(|row| attempt_json(row, &catalog.directory, display, &history, tz_offset))
        .collect::<Result<_, _>>()?;
    // A latest snapshot does not describe historical conversions. Keep the legacy nullable field.
    Ok(
        json!({ "totals": summaries, "daily": raw_daily, "dailyConverted": daily_converted, "attempts": counts.try_get::<i64,_>("attempts")?, "unpriced": counts.try_get::<i64,_>("unpriced")?,
        "items": items, "hasNext": has_next, "displayCurrency": display, "convertedTotal": converted_total.map(|value| value.to_string()), "fxMissingDays": missing_days, "fx": null }),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::catalog::RuntimeCatalog;
    use crate::config::AppConfig;
    use crate::metrics_cache::MetricsCache;
    use crate::script_engine::ScriptEngine;
    use crate::service::billing::{
        AttemptsQuery, DashboardQuery, query_billing_attempts_value, query_billing_dashboard_value,
    };
    use arc_swap::ArcSwap;
    use chrono::{Days, TimeZone};
    use std::sync::Arc;
    use uuid::Uuid;

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn billing_views_use_dated_rates_without_latest_snapshot_fallback(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        sqlx::raw_sql("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai');
            INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai');
            INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'project', 0, 'Project', 'openai', 'test');
            INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'model', 0, 'Model', 'openai');").execute(&pool).await?;
        let now = Utc::now();
        let first = now.date_naive() - Days::new(30);
        let second = first + Days::new(4);
        let root = Uuid::new_v4();
        let child = Uuid::new_v4();
        for (day, quote, rate) in [(first, "CNY", 7), (second, "CNY", 8), (second, "EUR", 1)] {
            sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate) VALUES ('frankfurter', $1, 'USD', $2, $3)")
                .bind(day).bind(quote).bind(Decimal::from(rate)).execute(&pool).await?;
        }
        let snapshot = json!({"target": "CNY", "fetchedAt": now, "rates": [{"base": "USD", "quote": "CNY", "date": now.date_naive(), "rate": "99", "fetchedAt": now}]});
        sqlx::query("UPDATE catalog_state SET billing_fx_rates = $1 WHERE singleton")
            .bind(snapshot)
            .execute(&pool)
            .await?;
        for (uid, parent, index, day, currency, amount) in [
            (root, None, 1_i16, first, "USD", 2),
            (child, Some(root), 2, second, "EUR", 3),
        ] {
            // At 17:00 UTC on the previous day, the billing date in Shanghai has already changed.
            let ts = Utc.from_utc_datetime(&(day - Days::new(1)).and_hms_opt(17, 0, 0).unwrap());
            sqlx::query("INSERT INTO request_logs (request_uid, parent_request_uid, attempt_index, created_at, project_id, call_model_id, provider_id, model_id, status_code, billing_currency, billing_amount) VALUES ($1, $2, $3, $4, 'prj_11111111', 'cml_11111111', 'prv_11111111', 'mdl_11111111', 200, $5, $6)")
                .bind(uid).bind(parent).bind(index).bind(ts).bind(currency).bind(Decimal::from(amount)).execute(&pool).await?;
        }
        let mut cfg = AppConfig::default();
        cfg.ui.timezone = "Asia/Shanghai".into();
        cfg.billing.display_currency = Some("CNY".into());
        let catalog = Arc::new(ArcSwap::from_pointee(RuntimeCatalog::new(
            vec![],
            vec![],
            vec![],
        )));
        let mut state = AppState::new(
            cfg.clone(),
            catalog,
            MetricsCache::new(&cfg.metrics),
            ScriptEngine::new(cfg.script_engine.clone()),
            Some(pool.clone()),
            None,
        )?;
        // Keep the missing-rate assertions independent of the background backfill.
        state.http_client = reqwest::Client::builder()
            .no_proxy()
            .resolve("api.frankfurter.dev", "127.0.0.1:9".parse()?)
            .build()?;
        let report = ReportQuery {
            from: first,
            to: second,
            project_id: None,
            provider_id: None,
            model_id: None,
            page: None,
        };
        let dashboard = DashboardQuery {
            request_uids: vec![root, child],
            ..DashboardQuery::default()
        };
        let attempts = AttemptsQuery {
            request_uid: root,
            page: None,
        };
        let report_result = query_billing_report_value(&state, &report).await.unwrap();
        assert_eq!(report_result["convertedTotal"], "38");
        assert_eq!(report_result["dailyConverted"][first.to_string()], "14");
        assert_eq!(report_result["dailyConverted"][second.to_string()], "24");
        assert_eq!(
            report_result["totals"],
            json!([{ "currency": "EUR", "amount": "3", "count": 1 }, { "currency": "USD", "amount": "2", "count": 1 }])
        );
        let dashboard_result = query_billing_dashboard_value(&state, &dashboard)
            .await
            .unwrap();
        assert_eq!(dashboard_result["convertedTotal"], "38");
        assert_eq!(dashboard_result["days"][0]["wallAmount"], "14");
        assert!(
            dashboard_result["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["requestUid"] == root.to_string()
                    && item["convertedAmount"] == "14")
        );
        let attempts_result = query_billing_attempts_value(&state, &attempts)
            .await
            .unwrap();
        assert_eq!(attempts_result["items"][0]["convertedAmount"], "14");
        assert_eq!(attempts_result["items"][1]["convertedAmount"], "24");
        let recent = || async {
            let catalog = state.catalog.load();
            crate::db::query_recent_requests(
                &pool,
                &catalog,
                Some("CNY"),
                8 * 3600,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                1,
                20,
            )
            .await
        };
        assert_eq!(
            recent().await?.items[1].billing_converted_amount.as_deref(),
            Some("14")
        );
        sqlx::query("DELETE FROM billing_fx_daily WHERE rate_date = $1")
            .bind(first)
            .execute(&pool)
            .await?;
        assert!(recent().await?.items[1].billing_converted_amount.is_none());
        let attempts_result = query_billing_attempts_value(&state, &attempts)
            .await
            .unwrap();
        assert_eq!(attempts_result["items"][0]["amount"], "2");
        assert!(attempts_result["items"][0]["convertedAmount"].is_null());
        let report_result = query_billing_report_value(&state, &report).await.unwrap();
        assert!(report_result["convertedTotal"].is_null());
        assert_eq!(report_result["fxMissingDays"], 1);
        assert!(report_result["dailyConverted"][first.to_string()].is_null());
        let dashboard_result = query_billing_dashboard_value(&state, &dashboard)
            .await
            .unwrap();
        assert!(dashboard_result["convertedTotal"].is_null());
        assert_eq!(dashboard_result["fxMissingDays"], 1);
        assert!(dashboard_result["days"][0]["wallAmount"].is_null());
        Ok(())
    }
}
