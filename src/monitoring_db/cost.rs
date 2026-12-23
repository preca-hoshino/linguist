//! Cost monitoring queries and exact-currency aggregation.

use super::{
    BTreeMap, BTreeSet, BillingConfig, CostBucket, CostComponentTotals, CostDetailRow,
    CostMonitoringResponse, CostRankItem, CostSeriesMeta, CostSummary, CurrencyTotal, Decimal,
    FromStr, HashMap, MonitoringFilter, NaiveDateTime, NamedCount, PgPool, Result, Row,
    RuntimeCatalog, ToPrimitive, UiConfig, build_meta, resolve_window,
};

mod helpers;

/// Sums amounts already converted to the selected currency.
fn convert_decimal_map(amounts: &BTreeMap<String, Decimal>, target_currency: Option<&str>) -> f64 {
    match target_currency {
        Some(target) => amounts.get(target).copied().unwrap_or(Decimal::ZERO),
        None => Decimal::ZERO,
    }
    .to_f64()
    .unwrap_or(0.0)
}

/// Parses a `Decimal` string returned by PostgreSQL `NUMERIC::text`, defaulting to zero.
fn parse_decimal_or_zero(raw: &str) -> Decimal {
    Decimal::from_str(raw.trim()).unwrap_or(Decimal::ZERO)
}

/// Accumulates `Decimal` into a currency map safely.
fn add_currency_amount(map: &mut BTreeMap<String, Decimal>, currency: &str, amount: Decimal) {
    if amount <= Decimal::ZERO {
        return;
    }
    let entry = map.entry(currency.to_string()).or_default();
    if let Some(sum) = entry.checked_add(amount) {
        *entry = sum;
    }
}

/// Per-bucket mutable accumulator for cost queries.
#[derive(Default)]
struct CostBucketAcc {
    /// Total priced amounts per currency.
    total_currencies: BTreeMap<String, Decimal>,
    /// Per-model amounts per currency.
    by_model: HashMap<String, BTreeMap<String, Decimal>>,
    /// Per-project amounts per currency.
    by_project: HashMap<String, BTreeMap<String, Decimal>>,
    /// Input cost per currency.
    input_currencies: BTreeMap<String, Decimal>,
    /// Output cost per currency.
    output_currencies: BTreeMap<String, Decimal>,
    /// Cache read cost per currency.
    cache_read_currencies: BTreeMap<String, Decimal>,
    /// Cache write cost per currency.
    cache_write_currencies: BTreeMap<String, Decimal>,
    /// Other/miscellaneous cost per currency.
    other_currencies: BTreeMap<String, Decimal>,
    /// Count of priced requests.
    priced_requests: i64,
    /// Count of unpriced requests.
    unpriced_count: i64,
    /// Count of script errors.
    script_error_count: i64,
    /// Total tokens across priced requests.
    priced_tokens: i64,
}

/// Per-entity mutable accumulator for cost rankings and detail accounting.
#[derive(Default)]
struct CostRankAcc {
    /// Display name.
    name: String,
    /// Total amounts per currency.
    currencies: BTreeMap<String, Decimal>,
    /// Input component per currency.
    input_currencies: BTreeMap<String, Decimal>,
    /// Output component per currency.
    output_currencies: BTreeMap<String, Decimal>,
    /// Cache read+write component per currency.
    cache_currencies: BTreeMap<String, Decimal>,
    /// Other component per currency.
    other_currencies: BTreeMap<String, Decimal>,
    /// Unpriced requests.
    unpriced_count: i64,
    /// Total requests.
    request_count: i64,
    /// Total tokens across priced requests.
    priced_tokens: i64,
}

/// Queries the `cost` (成本) monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines)]
pub async fn query_cost_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    billing_cfg: &BillingConfig,
    filter: &MonitoringFilter<'_>,
) -> Result<CostMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);

    let rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            (created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int))::date AS billing_day,
            project_id,
            provider_id,
            model_id,
            billing_currency,
            COALESCE(billing_status, 'unpriced') AS b_status,
            COUNT(*)::BIGINT AS row_count,
            COUNT(*) FILTER (WHERE billing_amount IS NOT NULL AND billing_currency IS NOT NULL)::BIGINT AS priced_count,
            COALESCE(SUM(total_tokens) FILTER (WHERE billing_amount IS NOT NULL AND billing_currency IS NOT NULL), 0)::BIGINT AS priced_tokens,
            COALESCE(SUM(billing_amount) FILTER (WHERE billing_amount IS NOT NULL AND billing_currency IS NOT NULL), 0)::text AS sum_amount,
            COALESCE(SUM(CASE WHEN billing_amount IS NOT NULL AND billing_currency IS NOT NULL AND billing_details->>'inputAmount' ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (billing_details->>'inputAmount')::numeric ELSE 0 END), 0)::text AS sum_input_amt,
            COALESCE(SUM(CASE WHEN billing_amount IS NOT NULL AND billing_currency IS NOT NULL AND billing_details->>'outputAmount' ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (billing_details->>'outputAmount')::numeric ELSE 0 END), 0)::text AS sum_output_amt,
            COALESCE(SUM(CASE WHEN billing_amount IS NOT NULL AND billing_currency IS NOT NULL AND billing_details->>'cacheReadAmount' ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (billing_details->>'cacheReadAmount')::numeric ELSE 0 END), 0)::text AS sum_cache_read_amt,
            COALESCE(SUM(CASE WHEN billing_amount IS NOT NULL AND billing_currency IS NOT NULL AND billing_details->>'cacheWriteAmount' ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (billing_details->>'cacheWriteAmount')::numeric ELSE 0 END), 0)::text AS sum_cache_write_amt,
            COALESCE(SUM(CASE WHEN billing_amount IS NOT NULL AND billing_currency IS NOT NULL AND billing_details->>'otherAmount' ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (billing_details->>'otherAmount')::numeric ELSE 0 END), 0)::text AS sum_other_amt
        FROM request_logs
        WHERE created_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR created_at < $4)
          AND ($5::TEXT IS NULL OR project_id = $5)
          AND ($6::TEXT IS NULL OR provider_id = $6)
          AND ($7::TEXT IS NULL OR model_id = $7)
          AND ($8::TEXT IS NULL OR model_type = $8)
        GROUP BY bucket, billing_day, project_id, provider_id, model_id, billing_currency, COALESCE(billing_status, 'unpriced')
        ",
    )
    .bind(win.pg_unit)
    .bind(win.offset_secs)
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let seen_in_rows: BTreeSet<String> = rows
        .iter()
        .filter_map(|row| {
            row.try_get::<Option<String>, _>("billing_currency")
                .ok()
                .flatten()
        })
        .collect();
    let target_owned = billing_cfg.display_currency.clone().or_else(|| {
        (seen_in_rows.len() == 1)
            .then(|| seen_in_rows.iter().next().cloned())
            .flatten()
    });
    let target_currency = target_owned.as_deref();
    let start_day = crate::db::local_stat_date(win.start_utc, win.offset_secs);
    let end_day = crate::db::local_stat_date(
        win.end_utc.unwrap_or_else(chrono::Utc::now),
        win.offset_secs,
    );
    let history = crate::billing::fx_history::load(pool, start_day, end_day).await?;
    let mut missing_rates: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut converted_totals: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut bucket_accs: HashMap<NaiveDateTime, CostBucketAcc> = HashMap::new();
    let mut model_ranks: HashMap<String, CostRankAcc> = HashMap::new();
    let mut project_ranks: HashMap<String, CostRankAcc> = HashMap::new();
    let mut provider_ranks: HashMap<String, CostRankAcc> = HashMap::new();
    let mut raw_currency_totals: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut status_counts_map: BTreeMap<String, i64> = BTreeMap::new();
    let mut total_input_cur: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut total_output_cur: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut total_cache_read_cur: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut total_cache_write_cur: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut total_other_cur: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut total_priced_reqs = 0i64;
    let mut total_unpriced_reqs = 0i64;
    let mut total_script_errors = 0i64;
    let mut total_priced_tokens = 0i64;

    for row in rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        let billing_day: chrono::NaiveDate = row.try_get("billing_day")?;
        let project_id = row
            .try_get::<Option<String>, _>("project_id")?
            .unwrap_or_else(|| "system".into());
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let project_name = catalog.directory.project_display(&project_id).1;
        let provider_name = catalog.directory.provider_display(&provider_id).1;
        let model_name = catalog.directory.model_display(&provider_id, &model_id).1;
        let currency: Option<String> = row.try_get("billing_currency")?;
        let b_status: String = row.try_get("b_status")?;
        let row_count: i64 = row.try_get("row_count")?;
        let priced_count: i64 = row.try_get("priced_count")?;
        let priced_tokens: i64 = row.try_get("priced_tokens")?;
        let sum_amount_str: String = row.try_get("sum_amount")?;
        let sum_input_str: String = row.try_get("sum_input_amt")?;
        let sum_output_str: String = row.try_get("sum_output_amt")?;
        let sum_cache_read_str: String = row.try_get("sum_cache_read_amt")?;
        let sum_cache_write_str: String = row.try_get("sum_cache_write_amt")?;
        let sum_other_str: String = row.try_get("sum_other_amt")?;

        *status_counts_map.entry(b_status.clone()).or_insert(0) += row_count;

        let model_key = format!("{provider_id}/{model_id}");
        let acc = bucket_accs.entry(dt).or_default();
        let proj_acc = project_ranks
            .entry(project_id.clone())
            .or_insert_with(|| CostRankAcc {
                name: project_name,
                ..CostRankAcc::default()
            });
        let provider_acc = provider_ranks
            .entry(provider_id)
            .or_insert_with(|| CostRankAcc {
                name: provider_name,
                ..CostRankAcc::default()
            });
        let mod_acc = model_ranks
            .entry(model_key.clone())
            .or_insert_with(|| CostRankAcc {
                name: model_name,
                ..CostRankAcc::default()
            });
        proj_acc.request_count += row_count;
        provider_acc.request_count += row_count;
        mod_acc.request_count += row_count;

        if b_status == "script_error" {
            acc.script_error_count += row_count;
            total_script_errors += row_count;
        }

        let unpriced_in_group = row_count.saturating_sub(priced_count);
        if unpriced_in_group > 0 {
            acc.unpriced_count += unpriced_in_group;
            total_unpriced_reqs += unpriced_in_group;
            proj_acc.unpriced_count += unpriced_in_group;
            provider_acc.unpriced_count += unpriced_in_group;
            mod_acc.unpriced_count += unpriced_in_group;
        }

        if priced_count > 0
            && let Some(curr) = currency
        {
            let amt = parse_decimal_or_zero(&sum_amount_str);
            acc.priced_requests += priced_count;
            acc.priced_tokens += priced_tokens;
            total_priced_reqs += priced_count;
            total_priced_tokens += priced_tokens;
            proj_acc.priced_tokens += priced_tokens;
            provider_acc.priced_tokens += priced_tokens;
            mod_acc.priced_tokens += priced_tokens;

            add_currency_amount(&mut raw_currency_totals, &curr, amt);
            let rate = target_currency.and_then(|target| {
                history
                    .rate_for(&curr, target, billing_day)
                    .map(|value| value.0)
            });
            let Some(rate) = rate else {
                if !amt.is_zero() {
                    *missing_rates.entry(curr).or_default() += amt;
                }
                continue;
            };
            let converted_currency = target_currency.unwrap_or(&curr);
            let amt = amt
                .checked_mul(rate)
                .ok_or_else(|| anyhow::anyhow!("historical FX amount overflow"))?;
            add_currency_amount(&mut converted_totals, converted_currency, amt);
            let curr = converted_currency.to_owned();
            add_currency_amount(&mut acc.total_currencies, &curr, amt);
            add_currency_amount(acc.by_model.entry(model_key).or_default(), &curr, amt);
            add_currency_amount(acc.by_project.entry(project_id).or_default(), &curr, amt);
            add_currency_amount(&mut proj_acc.currencies, &curr, amt);
            add_currency_amount(&mut provider_acc.currencies, &curr, amt);
            add_currency_amount(&mut mod_acc.currencies, &curr, amt);

            let converted = |value: &str| {
                parse_decimal_or_zero(value)
                    .checked_mul(rate)
                    .ok_or_else(|| anyhow::anyhow!("historical FX component overflow"))
            };
            let d_in = converted(&sum_input_str)?;
            let d_out = converted(&sum_output_str)?;
            let cache_read_amt = converted(&sum_cache_read_str)?;
            let cache_write_amt = converted(&sum_cache_write_str)?;
            let d_other = converted(&sum_other_str)?;
            let d_cache = cache_read_amt
                .checked_add(cache_write_amt)
                .ok_or_else(|| anyhow::anyhow!("historical FX cache component overflow"))?;

            add_currency_amount(&mut acc.input_currencies, &curr, d_in);
            add_currency_amount(&mut acc.output_currencies, &curr, d_out);
            add_currency_amount(&mut acc.cache_read_currencies, &curr, cache_read_amt);
            add_currency_amount(&mut acc.cache_write_currencies, &curr, cache_write_amt);
            add_currency_amount(&mut acc.other_currencies, &curr, d_other);

            add_currency_amount(&mut total_input_cur, &curr, d_in);
            add_currency_amount(&mut total_output_cur, &curr, d_out);
            add_currency_amount(&mut total_cache_read_cur, &curr, cache_read_amt);
            add_currency_amount(&mut total_cache_write_cur, &curr, cache_write_amt);
            add_currency_amount(&mut total_other_cur, &curr, d_other);

            for target in [&mut *proj_acc, &mut *provider_acc, &mut *mod_acc] {
                add_currency_amount(&mut target.input_currencies, &curr, d_in);
                add_currency_amount(&mut target.output_currencies, &curr, d_out);
                add_currency_amount(&mut target.cache_currencies, &curr, d_cache);
                add_currency_amount(&mut target.other_currencies, &curr, d_other);
            }
        }
    }

    let mut rank_by_model = helpers::build_cost_ranks(&model_ranks, target_currency);
    let mut rank_by_project = helpers::build_cost_ranks(&project_ranks, target_currency);
    let mut rank_by_provider = helpers::build_cost_ranks(&provider_ranks, target_currency);

    let (top_keys, series_keys) = helpers::build_cost_series_keys(&rank_by_model);
    let (top_proj_keys, project_series_keys) = helpers::build_cost_series_keys(&rank_by_project);

    let buckets = win
        .buckets
        .into_iter()
        .map(|(dt, label)| {
            let Some(acc) = bucket_accs.remove(&dt) else {
                return CostBucket {
                    label,
                    total_amount: 0.0,
                    unpriced_count: 0,
                    script_error_count: 0,
                    by_model: BTreeMap::new(),
                    by_project: BTreeMap::new(),
                    input_amount: 0.0,
                    output_amount: 0.0,
                    cache_read_amount: 0.0,
                    cache_write_amount: 0.0,
                    other_amount: 0.0,
                    cost_per_1m_tokens: 0.0,
                    avg_cost_per_request: 0.0,
                };
            };
            let total_amount = convert_decimal_map(&acc.total_currencies, target_currency);
            let by_model = helpers::fold_cost_series(acc.by_model, &top_keys, target_currency);
            let by_project =
                helpers::fold_cost_series(acc.by_project, &top_proj_keys, target_currency);
            #[allow(clippy::cast_precision_loss)]
            let cost_per_1m_tokens = if acc.priced_tokens > 0 {
                total_amount * 1_000_000.0 / (acc.priced_tokens as f64)
            } else {
                0.0
            };
            #[allow(clippy::cast_precision_loss)]
            let avg_cost_per_request = if acc.priced_requests > 0 {
                total_amount / (acc.priced_requests as f64)
            } else {
                0.0
            };
            CostBucket {
                label,
                total_amount,
                unpriced_count: acc.unpriced_count,
                script_error_count: acc.script_error_count,
                by_model,
                by_project,
                input_amount: convert_decimal_map(&acc.input_currencies, target_currency),
                output_amount: convert_decimal_map(&acc.output_currencies, target_currency),
                cache_read_amount: convert_decimal_map(&acc.cache_read_currencies, target_currency),
                cache_write_amount: convert_decimal_map(
                    &acc.cache_write_currencies,
                    target_currency,
                ),
                other_amount: convert_decimal_map(&acc.other_currencies, target_currency),
                cost_per_1m_tokens,
                avg_cost_per_request,
            }
        })
        .collect();

    let total_amount = convert_decimal_map(&converted_totals, target_currency);
    let fx_complete = missing_rates.is_empty();
    let total_reqs_all = total_priced_reqs + total_unpriced_reqs;
    #[allow(clippy::cast_precision_loss)]
    let summary = CostSummary {
        total_amount: fx_complete.then_some(total_amount),
        cost_per_1m_tokens: fx_complete.then_some(if total_priced_tokens > 0 {
            total_amount * 1_000_000.0 / (total_priced_tokens as f64)
        } else {
            0.0
        }),
        avg_cost_per_request: fx_complete.then_some(if total_priced_reqs > 0 {
            total_amount / (total_priced_reqs as f64)
        } else {
            0.0
        }),
        priced_count: total_priced_reqs,
        unpriced_count: total_unpriced_reqs,
        script_error_count: total_script_errors,
        coverage_rate: if total_reqs_all > 0 {
            (total_priced_reqs as f64) * 100.0 / (total_reqs_all as f64)
        } else {
            0.0
        },
        currency_totals: raw_currency_totals
            .into_iter()
            .filter_map(|(currency, dec)| {
                dec.to_f64()
                    .map(|amount| CurrencyTotal { currency, amount })
            })
            .collect(),
    };

    let component_totals = CostComponentTotals {
        input_amount: convert_decimal_map(&total_input_cur, target_currency),
        output_amount: convert_decimal_map(&total_output_cur, target_currency),
        cache_read_amount: convert_decimal_map(&total_cache_read_cur, target_currency),
        cache_write_amount: convert_decimal_map(&total_cache_write_cur, target_currency),
        other_amount: convert_decimal_map(&total_other_cur, target_currency),
    };

    let billing_status_counts = status_counts_map
        .into_iter()
        .map(|(name, count)| NamedCount { name, count })
        .collect();

    let mut detail_rows = Vec::new();
    helpers::append_cost_details(&mut detail_rows, "model", &model_ranks, target_currency);
    helpers::append_cost_details(&mut detail_rows, "project", &project_ranks, target_currency);
    helpers::append_cost_details(
        &mut detail_rows,
        "provider",
        &provider_ranks,
        target_currency,
    );

    rank_by_model.truncate(10);
    rank_by_project.truncate(10);
    rank_by_provider.truncate(10);

    Ok(CostMonitoringResponse {
        meta,
        currency: target_currency.map(str::to_string),
        fx_complete,
        fx_missing: missing_rates
            .into_iter()
            .filter_map(|(currency, dec)| {
                dec.to_f64()
                    .map(|amount| CurrencyTotal { currency, amount })
            })
            .collect(),
        summary,
        component_totals: fx_complete.then_some(component_totals),
        series_keys: if fx_complete { series_keys } else { Vec::new() },
        project_series_keys: if fx_complete {
            project_series_keys
        } else {
            Vec::new()
        },
        buckets: if fx_complete { buckets } else { Vec::new() },
        rank_by_project: if fx_complete {
            rank_by_project
        } else {
            Vec::new()
        },
        rank_by_model: if fx_complete {
            rank_by_model
        } else {
            Vec::new()
        },
        rank_by_provider: if fx_complete {
            rank_by_provider
        } else {
            Vec::new()
        },
        billing_status_counts,
        detail_rows: if fx_complete { detail_rows } else { Vec::new() },
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use chrono::{DateTime, Utc};

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn historical_rates_convert_by_day_and_hide_incomplete_costs(pool: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'project', 0, 'Project', 'openai', 'test')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate) VALUES ('frankfurter', '2026-01-09', 'USD', 'CNY', 7), ('frankfurter', '2026-01-12', 'USD', 'CNY', 8)").execute(&pool).await?;
        for (time, amount) in [("2026-01-10T00:00:00Z", "2"), ("2026-01-12T00:00:00Z", "3")] {
            sqlx::query("INSERT INTO request_logs (request_uid, created_at, project_id, call_model_id, provider_id, model_id, status_code, billing_amount, billing_currency, billing_status, total_tokens, billing_details) VALUES ($1, $2, 'prj_11111111', 'cml_11111111', 'prv_11111111', 'mdl_11111111', 200, $3, 'USD', 'priced', 100, $4)")
                .bind(uuid::Uuid::new_v4())
                .bind(DateTime::parse_from_rfc3339(time)?.with_timezone(&Utc))
                .bind(Decimal::from_str(amount)?)
                .bind(serde_json::json!({"inputAmount": amount}))
                .execute(&pool).await?;
        }
        let catalog = RuntimeCatalog::new(vec![], vec![], vec![]);
        let ui = UiConfig {
            timezone: "UTC".into(),
            ..UiConfig::default()
        };
        let billing = BillingConfig {
            display_currency: Some("CNY".into()),
        };
        let start = DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")?.with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-01-13T00:00:00Z")?.with_timezone(&Utc);
        let filter = MonitoringFilter {
            range: "custom",
            granularity: "day",
            start_time: Some(start),
            end_time: Some(end),
            project_id: None,
            provider_id: None,
            model_id: None,
            model_type: None,
            stream_mode: None,
        };
        let report = query_cost_monitoring(&pool, &catalog, &ui, &billing, &filter).await?;
        assert!(report.fx_complete);
        assert_eq!(report.summary.total_amount, Some(38.0));
        assert_eq!(
            report.buckets.iter().map(|b| b.total_amount).sum::<f64>(),
            38.0
        );
        assert_eq!(
            report
                .component_totals
                .expect("complete totals")
                .input_amount,
            38.0
        );
        assert_eq!(report.summary.currency_totals[0].currency, "USD");
        assert_eq!(report.summary.currency_totals[0].amount, 5.0);

        sqlx::query("DELETE FROM billing_fx_daily WHERE rate_date = '2026-01-09'")
            .execute(&pool)
            .await?;
        let incomplete = query_cost_monitoring(&pool, &catalog, &ui, &billing, &filter).await?;
        assert!(!incomplete.fx_complete);
        assert_eq!(incomplete.summary.total_amount, None);
        assert!(incomplete.buckets.is_empty());
        assert!(incomplete.component_totals.is_none());
        assert_eq!(incomplete.fx_missing[0].currency, "USD");
        assert_eq!(incomplete.fx_missing[0].amount, 2.0);
        Ok(())
    }
}
