//! Decimal billing draft API exposed to lifecycle runtimes.

use anyhow::{Result, anyhow, bail};
use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsArgs, JsNativeError, JsResult, JsValue, NativeFunction, js_string};
use rust_decimal::Decimal;
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;

mod pricing;

use super::js_http_fetch;
use super::{BillingLineItem, CostItemKind, DraftBuffer, HOST_SLOTS, UsageOverride};
use pricing::js_tier_billing;

/// Registers the global `linguist` helper object inside Boa.
pub(super) fn register_linguist_globals(boa: &mut Context, slot_id: u64) -> Result<()> {
    boa.insert_data(slot_id);

    let http_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_http_fetch(args, ctx, true)),
            js_string!("fetchJson"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_http_fetch(args, ctx, false)),
            js_string!("fetchText"),
            2,
        )
        .build();

    let kv_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_kv_get(args, ctx)),
            js_string!("get"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_kv_set(args, ctx)),
            js_string!("set"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_kv_del(args, ctx)),
            js_string!("del"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_kv_incr(args, ctx)),
            js_string!("incr"),
            3,
        )
        .build();

    let config_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_config_get(args, ctx)),
            js_string!("get"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_config_has(args, ctx)),
            js_string!("has"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, ctx| js_config_all(ctx)),
            js_string!("all"),
            0,
        )
        .build();

    let secrets_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_secrets_get(args, ctx)),
            js_string!("get"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_secrets_has(args, ctx)),
            js_string!("has"),
            1,
        )
        .build();

    let linguist_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_cost_per_million(args, ctx)),
            js_string!("costPerMillion"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_dec_add(args, ctx)),
            js_string!("decAdd"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_dec_sub(args, ctx)),
            js_string!("decSub"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_dec_mul(args, ctx)),
            js_string!("decMul"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_tier_billing(args, ctx)),
            js_string!("tierBilling"),
            2,
        )
        .property(js_string!("http"), http_obj, Attribute::READONLY)
        .property(js_string!("kv"), kv_obj, Attribute::READONLY)
        .property(js_string!("config"), config_obj, Attribute::READONLY)
        .property(js_string!("secrets"), secrets_obj, Attribute::READONLY)
        .build();

    boa.register_global_property(js_string!("linguist"), linguist_obj, Attribute::READONLY)
        .map_err(|err| anyhow!("failed to register global linguist object: {err}"))?;

    Ok(())
}

/// Builds the `b.draft` object with native `BillingDraft` callbacks.
#[allow(clippy::too_many_lines)]
pub(super) fn build_draft_js_object(boa: &mut Context, slot_id: u64) -> JsValue {
    let _ = slot_id;
    ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                let curr = args
                    .get_or_undefined(0)
                    .to_string(ctx)?
                    .to_std_string_escaped();
                with_draft(ctx, |d| d.currency = Some(curr))?;
                Ok(JsValue::undefined())
            }),
            js_string!("setCurrency"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                let status = args
                    .get_or_undefined(0)
                    .to_string(ctx)?
                    .to_std_string_escaped();
                if !matches!(
                    status.as_str(),
                    "priced" | "estimated" | "free" | "unpriced"
                ) {
                    return Err(JsNativeError::typ()
                        .with_message("invalid billing status")
                        .into());
                }
                with_draft(ctx, |d| d.status = Some(status))?;
                Ok(JsValue::undefined())
            }),
            js_string!("setStatus"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_draft_add_item(args, ctx)),
            js_string!("addItem"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_add_typed(args, ctx, CostItemKind::Input)
            }),
            js_string!("addInput"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_add_typed(args, ctx, CostItemKind::Output)
            }),
            js_string!("addOutput"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_add_typed(args, ctx, CostItemKind::CacheRead)
            }),
            js_string!("addCacheRead"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_add_typed(args, ctx, CostItemKind::CacheWrite)
            }),
            js_string!("addCacheWrite"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_add_typed(args, ctx, CostItemKind::Other)
            }),
            js_string!("addOther"),
            4,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_draft_set_total(args, ctx)),
            js_string!("setTotal"),
            3,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, ctx| {
                with_draft(ctx, |d| {
                    d.items.clear();
                    d.currency = None;
                    d.status = None;
                    d.meta.clear();
                })?;
                Ok(JsValue::undefined())
            }),
            js_string!("reset"),
            0,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, ctx| {
                with_draft(ctx, |d| d.frozen = true)?;
                Ok(JsValue::undefined())
            }),
            js_string!("freeze"),
            0,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                let key = args
                    .get_or_undefined(0)
                    .to_string(ctx)?
                    .to_std_string_escaped();
                let val = args.get_or_undefined(1).to_json(ctx)?;
                with_draft(ctx, |d| {
                    d.meta.insert(key, val);
                })?;
                Ok(JsValue::undefined())
            }),
            js_string!("setMeta"),
            2,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                js_draft_override_usage(args, ctx)
            }),
            js_string!("overrideUsage"),
            1,
        )
        .build()
        .into()
}

/// Reads the active slot ID from the active Boa context.
pub(super) fn active_slot_id(ctx: &mut Context) -> JsResult<u64> {
    ctx.get_data::<u64>().copied().ok_or_else(|| {
        JsNativeError::typ()
            .with_message("missing host slot id")
            .into()
    })
}

/// Mutates the active `DraftBuffer` unless frozen.
pub(super) fn with_draft<F>(ctx: &mut Context, f: F) -> JsResult<()>
where
    F: FnOnce(&mut DraftBuffer),
{
    let slot_id = active_slot_id(ctx)?;
    HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        let mut draft = slot.draft.borrow_mut();
        if !draft.frozen {
            f(&mut draft);
        }
        Ok(())
    })
}

/// Implements `b.draft.addItem({ label, amount, kind?, quantity?, unitPrice? })`.
fn js_draft_add_item(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let val = args.get_or_undefined(0).to_json(ctx)?;
    let obj = val
        .as_object()
        .ok_or_else(|| JsNativeError::typ().with_message("addItem expects an object"))?;
    let label = obj
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("Item")
        .to_string();
    let amount = json_to_decimal_string(obj.get("amount"))?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .map_or(CostItemKind::Other, CostItemKind::from_js_str);
    let quantity = obj
        .get("quantity")
        .and_then(Value::as_str)
        .map(str::to_string);
    let unit_price = obj
        .get("unitPrice")
        .and_then(Value::as_str)
        .map(str::to_string);

    with_draft(ctx, |d| {
        d.items.push(BillingLineItem {
            label,
            amount,
            kind,
            quantity,
            unit_price,
        });
    })?;
    Ok(JsValue::undefined())
}

/// Implements `b.draft.addInput / addOutput / addCacheRead / addCacheWrite / addOther`.
fn js_draft_add_typed(
    args: &[JsValue],
    ctx: &mut Context,
    kind: CostItemKind,
) -> JsResult<JsValue> {
    let label = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let amt_val = args.get_or_undefined(1).to_json(ctx)?;
    let amount = json_to_decimal_string(Some(&amt_val))?;
    let quantity = if args.get_or_undefined(2).is_null_or_undefined() {
        None
    } else {
        Some(
            args.get_or_undefined(2)
                .to_string(ctx)?
                .to_std_string_escaped(),
        )
    };
    let unit_price = if args.get_or_undefined(3).is_null_or_undefined() {
        None
    } else {
        Some(
            args.get_or_undefined(3)
                .to_string(ctx)?
                .to_std_string_escaped(),
        )
    };
    with_draft(ctx, |d| {
        d.items.push(BillingLineItem {
            label,
            amount,
            kind,
            quantity,
            unit_price,
        });
    })?;
    Ok(JsValue::undefined())
}

/// Implements `b.draft.setTotal(currency, amount, label?)`.
fn js_draft_set_total(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let currency = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let amt_val = args.get_or_undefined(1).to_json(ctx)?;
    let amount = json_to_decimal_string(Some(&amt_val))?;
    let label = if args.get_or_undefined(2).is_null_or_undefined() {
        "总费用".to_string()
    } else {
        args.get_or_undefined(2)
            .to_string(ctx)?
            .to_std_string_escaped()
    };
    with_draft(ctx, |d| {
        d.items.clear();
        d.currency = Some(currency);
        d.items.push(BillingLineItem {
            label,
            amount,
            kind: CostItemKind::Other,
            quantity: None,
            unit_price: None,
        });
    })?;
    Ok(JsValue::undefined())
}

/// Implements `b.draft.overrideUsage(patch)`.
fn js_draft_override_usage(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let json_val = args.get_or_undefined(0).to_json(ctx)?;
    let patch: UsageOverride = serde_json::from_value(json_val).map_err(|err| {
        JsNativeError::typ().with_message(format!("invalid usage override: {err}"))
    })?;
    with_draft(ctx, |d| {
        let target = d.usage_override.get_or_insert_with(UsageOverride::default);
        if patch.input_tokens.is_some() {
            target.input_tokens = patch.input_tokens;
        }
        if patch.output_tokens.is_some() {
            target.output_tokens = patch.output_tokens;
        }
        if patch.cache_read_tokens.is_some() {
            target.cache_read_tokens = patch.cache_read_tokens;
        }
        if patch.cache_creation_tokens.is_some() {
            target.cache_creation_tokens = patch.cache_creation_tokens;
        }
        if patch.reasoning_tokens.is_some() {
            target.reasoning_tokens = patch.reasoning_tokens;
        }
        if let Some(extra) = patch.extra_tokens {
            let map = target.extra_tokens.get_or_insert_with(BTreeMap::new);
            for (k, v) in extra {
                map.insert(k, v);
            }
        }
    })?;
    Ok(JsValue::undefined())
}

/// Converts a JSON string/number value into a validated decimal string.
fn json_to_decimal_string(val: Option<&Value>) -> JsResult<String> {
    let Some(v) = val else {
        return Err(JsNativeError::typ()
            .with_message("missing decimal amount")
            .into());
    };
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => {
            return Err(JsNativeError::typ()
                .with_message("decimal amount must be string or number")
                .into());
        }
    };
    let d = Decimal::from_str(&s).map_err(|err| {
        JsNativeError::typ().with_message(format!("invalid decimal '{s}': {err}"))
    })?;
    Ok(d.normalize().to_string())
}

/// Parses a non-negative `Decimal` from string.
pub(super) fn parse_non_negative_decimal(s: &str) -> Result<Decimal> {
    let d = Decimal::from_str(s.trim())?;
    if d < Decimal::ZERO {
        bail!("negative monetary amount is not allowed: {s}");
    }
    Ok(d)
}

/// Parses a JS `JsValue` argument into a `Decimal`.
fn js_arg_to_decimal(val: &JsValue, ctx: &mut Context) -> JsResult<Decimal> {
    let s = val.to_string(ctx)?.to_std_string_escaped();
    Decimal::from_str(s.trim()).map_err(|err| {
        JsNativeError::typ()
            .with_message(format!("invalid decimal '{s}': {err}"))
            .into()
    })
}

/// Implements `linguist.costPerMillion(tokens, ratePerMillion)`.
fn js_cost_per_million(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let tokens_f = args.get_or_undefined(0).to_number(ctx)?;
    if !tokens_f.is_finite() || tokens_f < 0.0 {
        return Ok(JsValue::new(js_string!("0")));
    }
    #[allow(clippy::cast_possible_truncation)]
    let tokens = Decimal::from(tokens_f as i64);
    let rate = js_arg_to_decimal(args.get_or_undefined(1), ctx)?;
    let million = Decimal::from(1_000_000_u64);
    let cost = tokens
        .checked_mul(rate)
        .and_then(|v| v.checked_div(million))
        .ok_or_else(|| JsNativeError::range().with_message("decimal overflow"))?;
    Ok(JsValue::new(js_string!(cost.normalize().to_string())))
}

/// Implements `linguist.decAdd(...values)`.
fn js_dec_add(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut sum = Decimal::ZERO;
    for arg in args {
        let d = js_arg_to_decimal(arg, ctx)?;
        sum = sum
            .checked_add(d)
            .ok_or_else(|| JsNativeError::range().with_message("decimal addition overflow"))?;
    }
    Ok(JsValue::new(js_string!(sum.normalize().to_string())))
}

/// Implements `linguist.decSub(a, b)`.
fn js_dec_sub(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let a = js_arg_to_decimal(args.get_or_undefined(0), ctx)?;
    let b = js_arg_to_decimal(args.get_or_undefined(1), ctx)?;
    let diff = a
        .checked_sub(b)
        .ok_or_else(|| JsNativeError::range().with_message("decimal subtraction overflow"))?;
    Ok(JsValue::new(js_string!(diff.normalize().to_string())))
}

/// Implements `linguist.decMul(a, b)`.
fn js_dec_mul(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let a = js_arg_to_decimal(args.get_or_undefined(0), ctx)?;
    let b = js_arg_to_decimal(args.get_or_undefined(1), ctx)?;
    let prod = a
        .checked_mul(b)
        .ok_or_else(|| JsNativeError::range().with_message("decimal multiplication overflow"))?;
    Ok(JsValue::new(js_string!(prod.normalize().to_string())))
}

/// Resolves the active `(HttpContext, kv_scope, allow_kv_write)` from thread-local `HOST_SLOTS`.
fn active_kv_slot(ctx: &mut Context) -> JsResult<(super::HttpContext, String, bool)> {
    let slot_id = active_slot_id(ctx)?;
    HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        Ok((
            slot.http.clone(),
            slot.kv_scope.clone(),
            slot.allow_kv_write.get(),
        ))
    })
}

/// Parses an optional positive integer argument as `u64`.
fn optional_ttl_secs(val: &JsValue, ctx: &mut Context) -> JsResult<Option<u64>> {
    if val.is_null_or_undefined() {
        return Ok(None);
    }
    let num = val.to_number(ctx)?;
    if !num.is_finite() || num <= 0.0 {
        return Ok(None);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(Some((num.floor() as u64).max(1)))
}

/// Implements `linguist.kv.get(key)`.
fn js_kv_get(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let (http, scope, _allow_write) = active_kv_slot(ctx)?;
    match http.kv.get(&scope, &key) {
        Some(val) => JsValue::from_json(&val, ctx).map_err(|e| {
            JsNativeError::typ()
                .with_message(format!("failed converting kv value: {e}"))
                .into()
        }),
        None => Ok(JsValue::null()),
    }
}

/// Implements `linguist.kv.set(key, value, ttlSecs?)`.
fn js_kv_set(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let raw_val = args.get_or_undefined(1);
    let json_val = if raw_val.is_undefined() {
        Value::Null
    } else {
        raw_val.to_json(ctx)?
    };
    let ttl = optional_ttl_secs(args.get_or_undefined(2), ctx)?;
    let (http, scope, allow_write) = active_kv_slot(ctx)?;
    if !allow_write {
        return Err(JsNativeError::typ()
            .with_message("linguist.kv write operations are disabled in this hook phase")
            .into());
    }
    Ok(JsValue::new(http.kv.set(&scope, &key, json_val, ttl)))
}

/// Implements `linguist.kv.del(key)`.
fn js_kv_del(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let (http, scope, allow_write) = active_kv_slot(ctx)?;
    if !allow_write {
        return Err(JsNativeError::typ()
            .with_message("linguist.kv write operations are disabled in this hook phase")
            .into());
    }
    Ok(JsValue::new(http.kv.del(&scope, &key)))
}

/// Implements `linguist.kv.incr(key, delta?, ttlSecs?)`.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn js_kv_incr(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let delta_arg = args.get_or_undefined(1);
    let delta = if delta_arg.is_null_or_undefined() {
        1_i64
    } else {
        let d = delta_arg.to_number(ctx)?;
        if !d.is_finite() {
            return Ok(JsValue::null());
        }
        d.trunc() as i64
    };
    let ttl = optional_ttl_secs(args.get_or_undefined(2), ctx)?;
    let (http, scope, allow_write) = active_kv_slot(ctx)?;
    if !allow_write {
        return Err(JsNativeError::typ()
            .with_message("linguist.kv write operations are disabled in this hook phase")
            .into());
    }
    match http.kv.incr(&scope, &key, delta, ttl) {
        Some(n) => Ok(JsValue::new(n as f64)),
        None => Ok(JsValue::null()),
    }
}

/// Implements `linguist.config.get(key, fallback?)`.
fn js_config_get(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let fallback = args.get_or_undefined(1).clone();
    let slot_id = active_slot_id(ctx)?;
    let found = HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        let cfg = slot.script_config.borrow();
        let val = cfg
            .get(&key)
            .or_else(|| crate::script_engine::inspector::path::get_json_path(&cfg, &key))
            .cloned();
        Ok::<_, boa_engine::JsError>(val)
    })?;
    match found {
        Some(v) => JsValue::from_json(&v, ctx),
        None if !fallback.is_undefined() => Ok(fallback),
        None => Ok(JsValue::null()),
    }
}

/// Implements `linguist.config.has(key)`.
fn js_config_has(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let slot_id = active_slot_id(ctx)?;
    let exists = HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        let cfg = slot.script_config.borrow();
        Ok::<_, boa_engine::JsError>(
            cfg.contains_key(&key)
                || crate::script_engine::inspector::path::get_json_path(&cfg, &key).is_some(),
        )
    })?;
    Ok(JsValue::new(exists))
}

/// Implements `linguist.config.all()`.
fn js_config_all(ctx: &mut Context) -> JsResult<JsValue> {
    let slot_id = active_slot_id(ctx)?;
    let snapshot = HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        Ok::<_, boa_engine::JsError>(Value::Object((**slot.script_config.borrow()).clone()))
    })?;
    JsValue::from_json(&snapshot, ctx)
}

/// Implements `linguist.secrets.get(key)`.
fn js_secrets_get(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let slot_id = active_slot_id(ctx)?;
    let val = HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        if !slot.allow_secrets.get() {
            return Err(JsNativeError::typ()
                .with_message("linguist.secrets is disabled in this hook phase")
                .into());
        }
        Ok::<_, boa_engine::JsError>(slot.script_secrets.borrow().get(&key).map(str::to_string))
    })?;
    match val {
        Some(s) => Ok(JsValue::new(js_string!(s))),
        None => Ok(JsValue::null()),
    }
}

/// Implements `linguist.secrets.has(key)`.
fn js_secrets_has(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let slot_id = active_slot_id(ctx)?;
    let exists = HOST_SLOTS.with(|map| {
        let map_ref = map.borrow();
        let slot = map_ref
            .get(&slot_id)
            .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
        Ok::<_, boa_engine::JsError>(slot.script_secrets.borrow().contains_key(&key))
    })?;
    Ok(JsValue::new(exists))
}
