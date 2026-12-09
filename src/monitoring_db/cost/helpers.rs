//! Deterministic cost ranking and series projection helpers.

use super::{
    BTreeMap, BTreeSet, CostDetailRow, CostRankAcc, CostRankItem, CostSeriesMeta, Decimal, HashMap,
    RateSnapshot, convert_decimal_map,
};

/// Converts a map of `CostRankAcc` into sorted `CostRankItem`s.
pub(super) fn build_cost_ranks(
    map: &HashMap<String, CostRankAcc>,
    target_currency: Option<&str>,
    snapshot: Option<&RateSnapshot>,
) -> Vec<CostRankItem> {
    let mut out: Vec<CostRankItem> = map
        .iter()
        .map(|(id, acc)| CostRankItem {
            id: id.clone(),
            name: acc.name.clone(),
            amount: convert_decimal_map(&acc.currencies, target_currency, snapshot),
            unpriced_count: acc.unpriced_count,
            request_count: acc.request_count,
        })
        .collect();
    out.sort_by(|a, b| {
        b.amount
            .total_cmp(&a.amount)
            .then_with(|| b.request_count.cmp(&a.request_count))
    });
    out
}

/// Selects Top 5 series keys and optional `"__other__"` meta entry.
pub(super) fn build_cost_series_keys(
    ranks: &[CostRankItem],
) -> (BTreeSet<String>, Vec<CostSeriesMeta>) {
    let top_keys: BTreeSet<String> = ranks.iter().take(5).map(|i| i.id.clone()).collect();
    let mut series_keys: Vec<CostSeriesMeta> = ranks
        .iter()
        .take(5)
        .map(|i| CostSeriesMeta {
            key: i.id.clone(),
            name: i.name.clone(),
        })
        .collect();
    if ranks.len() > 5 {
        series_keys.push(CostSeriesMeta {
            key: "__other__".to_string(),
            name: "其他".to_string(),
        });
    }
    (top_keys, series_keys)
}

/// Folds per-entity currency maps into Top 5 + `"__other__"` float values.
pub(super) fn fold_cost_series(
    raw: HashMap<String, BTreeMap<String, Decimal>>,
    top_keys: &BTreeSet<String>,
    target_currency: Option<&str>,
    snapshot: Option<&RateSnapshot>,
) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for (k, curr_map) in raw {
        let target_k = if top_keys.contains(&k) {
            k
        } else {
            "__other__".to_string()
        };
        let val = convert_decimal_map(&curr_map, target_currency, snapshot);
        *out.entry(target_k).or_insert(0.0) += val;
    }
    out
}

/// Appends sorted `CostDetailRow` entries for one grouping dimension.
pub(super) fn append_cost_details(
    out: &mut Vec<CostDetailRow>,
    group_by: &str,
    map: &HashMap<String, CostRankAcc>,
    target_currency: Option<&str>,
    snapshot: Option<&RateSnapshot>,
) {
    let mut rows: Vec<CostDetailRow> = map
        .iter()
        .map(|(id, acc)| {
            let total_amount = convert_decimal_map(&acc.currencies, target_currency, snapshot);
            #[allow(clippy::cast_precision_loss)]
            let cost_per_1m_tokens = if acc.priced_tokens > 0 {
                total_amount * 1_000_000.0 / (acc.priced_tokens as f64)
            } else {
                0.0
            };
            CostDetailRow {
                group_by: group_by.to_string(),
                id: id.clone(),
                name: acc.name.clone(),
                total_amount,
                share_percent: 0.0,
                input_amount: convert_decimal_map(&acc.input_currencies, target_currency, snapshot),
                output_amount: convert_decimal_map(
                    &acc.output_currencies,
                    target_currency,
                    snapshot,
                ),
                cache_amount: convert_decimal_map(&acc.cache_currencies, target_currency, snapshot),
                other_amount: convert_decimal_map(&acc.other_currencies, target_currency, snapshot),
                cost_per_1m_tokens,
                request_count: acc.request_count,
                unpriced_count: acc.unpriced_count,
            }
        })
        .collect();

    let dim_total: f64 = rows.iter().map(|r| r.total_amount).sum();
    if dim_total > 0.0 {
        for r in &mut rows {
            r.share_percent = (r.total_amount * 100.0) / dim_total;
        }
    }
    rows.sort_by(|a, b| {
        b.total_amount
            .total_cmp(&a.total_amount)
            .then_with(|| b.request_count.cmp(&a.request_count))
    });
    rows.truncate(20);
    out.extend(rows);
}
