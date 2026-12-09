//! Standard tier-based billing calculation exposed to the script draft host.

use std::str::FromStr;

use boa_engine::{Context, JsArgs, JsNativeError, JsResult, JsValue};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::Value;

use super::with_draft;
use crate::script_engine::runtime::{BillingLineItem, CostItemKind};

/// Standard tier pricing spec accepted by `linguist.tierBilling(ctx, spec)`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsStandardPricingSpec {
    /// Currency code.
    currency: String,
    /// Optional price source label.
    #[serde(default)]
    source: String,
    /// Optional inclusive maximum prompt tokens.
    #[serde(default)]
    max_input_tokens: Option<i64>,
    /// Ordered tiers.
    tiers: Vec<JsStandardTier>,
}

/// Single price tier in `JsStandardPricingSpec`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsStandardTier {
    /// Inclusive lower prompt boundary.
    min_input_tokens: i64,
    /// Uncached input price per 1M tokens.
    input_price: String,
    /// Output price per 1M tokens.
    output_price: String,
    /// Optional cache read price per 1M tokens.
    #[serde(default)]
    cache_read_price: Option<String>,
    /// Cache write billing mode.
    cache_write_mode: String,
    /// Optional cache write price per 1M tokens.
    #[serde(default)]
    cache_write_price: Option<String>,
}

/// Implements `linguist.tierBilling(bCtx, spec)` using exact `Decimal` tier math.
#[allow(clippy::too_many_lines)]
pub(super) fn js_tier_billing(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let b_json = args.get_or_undefined(0).to_json(ctx)?;
    let spec_json = args.get_or_undefined(1).to_json(ctx)?;
    let spec: JsStandardPricingSpec = serde_json::from_value(spec_json)
        .map_err(|err| JsNativeError::typ().with_message(format!("invalid pricing spec: {err}")))?;

    let raw_usage = b_json.get("rawUsage").filter(|v| !v.is_null());
    if raw_usage.is_none() {
        return Ok(JsValue::undefined());
    }

    let tokens = b_json.get("tokens").and_then(Value::as_object);
    let prompt = tokens
        .and_then(|t| t.get("input"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let output = tokens
        .and_then(|t| t.get("output"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let cache_read = tokens
        .and_then(|t| t.get("cacheRead"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let cache_write = tokens
        .and_then(|t| t.get("cacheCreation"))
        .and_then(Value::as_i64)
        .unwrap_or(0);

    if spec.max_input_tokens.is_some_and(|max| prompt > max) {
        with_draft(ctx, |d| d.status = Some("unpriced".to_string()))?;
        return Ok(JsValue::undefined());
    }

    let Some(tier) = spec
        .tiers
        .iter()
        .rev()
        .find(|t| t.min_input_tokens <= prompt)
    else {
        return Ok(JsValue::undefined());
    };

    let input_rate = Decimal::from_str(&tier.input_price)
        .map_err(|e| JsNativeError::typ().with_message(format!("invalid inputPrice: {e}")))?;
    let output_rate = Decimal::from_str(&tier.output_price)
        .map_err(|e| JsNativeError::typ().with_message(format!("invalid outputPrice: {e}")))?;
    let read_rate = match &tier.cache_read_price {
        Some(p) => Decimal::from_str(p).map_err(|e| {
            JsNativeError::typ().with_message(format!("invalid cacheReadPrice: {e}"))
        })?,
        None => input_rate,
    };
    let write_rate = match tier.cache_write_mode.as_str() {
        "separate" => {
            Decimal::from_str(tier.cache_write_price.as_deref().unwrap_or("0")).map_err(|e| {
                JsNativeError::typ().with_message(format!("invalid cacheWritePrice: {e}"))
            })?
        }
        _ => input_rate,
    };

    let uncached_in = (prompt - cache_read - cache_write).max(0);
    let million = Decimal::from(1_000_000_u64);
    let calc = |tok: i64, rate: Decimal| -> String {
        Decimal::from(tok)
            .checked_mul(rate)
            .and_then(|v| v.checked_div(million))
            .unwrap_or(Decimal::ZERO)
            .normalize()
            .to_string()
    };

    let source = spec.source;
    with_draft(ctx, |d| {
        d.currency = Some(spec.currency);
        d.items.push(BillingLineItem {
            label: "普通输入".to_string(),
            amount: calc(uncached_in, input_rate),
            kind: CostItemKind::Input,
            quantity: Some(format!("{uncached_in} tok")),
            unit_price: Some(tier.input_price.clone()),
        });
        d.items.push(BillingLineItem {
            label: "输出".to_string(),
            amount: calc(output, output_rate),
            kind: CostItemKind::Output,
            quantity: Some(format!("{output} tok")),
            unit_price: Some(tier.output_price.clone()),
        });
        if cache_read > 0 {
            d.items.push(BillingLineItem {
                label: "缓存读取".to_string(),
                amount: calc(cache_read, read_rate),
                kind: CostItemKind::CacheRead,
                quantity: Some(format!("{cache_read} tok")),
                unit_price: tier.cache_read_price.clone(),
            });
        }
        if cache_write > 0 {
            d.items.push(BillingLineItem {
                label: "缓存写入".to_string(),
                amount: calc(cache_write, write_rate),
                kind: CostItemKind::CacheWrite,
                quantity: Some(format!("{cache_write} tok")),
                unit_price: tier.cache_write_price.clone(),
            });
        }
        if !source.is_empty() {
            d.meta.insert("source".to_string(), Value::String(source));
        }
    })?;

    Ok(JsValue::undefined())
}
