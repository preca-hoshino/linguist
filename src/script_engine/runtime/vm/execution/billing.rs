//! Billing hook execution and exact Decimal draft finalization.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as AnyhowContext, Result, anyhow, bail};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{JsValue, js_string};
use rust_decimal::Decimal;
use serde_json::{Map, json};

use crate::models::{CompiledScriptUnit, ScriptSecretMap};
use crate::script_engine::runtime::billing_host::{
    build_draft_js_object, parse_non_negative_decimal,
};

use super::super::super::{HOST_SLOTS, HttpContext};
use super::super::super::types::{BillingExecutionOutput, BillingInput, CostItemKind, DraftBuffer};
use super::super::{acquire_warm_vm, release_warm_vm};
use super::register_slot;
use super::resolve_js_promise;

/// Runs an ordered chain of `onBilling` modules (`Provider` -> `Model`) sharing one `b.draft`
/// on a warm Boa VM.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run_billing_chain_local(
    units: &[CompiledScriptUnit],
    input: &BillingInput,
    http: HttpContext,
) -> Result<BillingExecutionOutput> {
    let cpu_limit = Duration::from_millis(http.config.timeout_ms.max(1));
    let draft_rc = Rc::new(RefCell::new(DraftBuffer::default()));
    let kv_scope = units
        .first()
        .and_then(|u| u.owner.as_ref())
        .map_or_else(|| "billing".to_string(), |o| o.entity.id.clone());
    let (slot_id, slot_guard) = register_slot(
        http.clone(),
        units.iter().map(|unit| unit.compile_id).collect(),
        kv_scope,
        Rc::clone(&draft_rc),
        Arc::new(Map::new()),
        ScriptSecretMap::default(),
        http.config.max_http_calls_billing,
        http.config.billing_net_timeout_ms.max(100),
        true,
        true,
        true,
    );

    let mut vm = acquire_warm_vm(&http.config)?;
    vm.prepare(slot_id, cpu_limit);

    let input_json = serde_json::to_value(input).context("failed to serialize BillingInput")?;
    let b_val = JsValue::from_json(&input_json, &mut vm.boa)
        .map_err(|err| anyhow!("failed to convert BillingInput into JS VM: {err}"))?;
    if let Some(obj) = b_val.as_object() {
        let draft_obj = build_draft_js_object(&mut vm.boa, slot_id);
        obj.set(js_string!("draft"), draft_obj, false, &mut vm.boa)
            .map_err(|err| anyhow!("failed to attach b.draft: {err}"))?;
    }

    for unit in units {
        if !unit.has_on_billing {
            continue;
        }
        if draft_rc.borrow().frozen {
            break;
        }

        HOST_SLOTS.with(|map| {
            if let Some(slot) = map.borrow().get(&slot_id) {
                *slot.script_config.borrow_mut() = Arc::clone(&unit.resolved_config);
                *slot.script_secrets.borrow_mut() = unit.resolved_secrets.clone();
            }
        });

        let mut invocation = http
            .script_logs
            .get()
            .and_then(|sink| sink.start(unit, "onBilling", None));
        if let Some(item) = &mut invocation {
            item.running();
        }
        let outcome: Result<()> = async {
            vm.job_queue.reset(cpu_limit);
            let t0 = Instant::now();
            let module_obj = match vm.instantiate_module(unit.compile_id, &unit.js_code) {
                Ok(m) => m,
                Err(e) => {
                    vm.tainted = true;
                    return Err(e);
                }
            };
            let on_bill = module_obj
                .get(js_string!("onBilling"), &mut vm.boa)
                .map_err(|err| anyhow!("billing script '{}' error: {err}", unit.id))?;
            let promise_val = if let Some(callable) = on_bill.as_callable() {
                match callable.call(
                    &JsValue::undefined(),
                    std::slice::from_ref(&b_val),
                    &mut vm.boa,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        vm.tainted = true;
                        bail!("billing script '{}' runtime error: {err}", unit.id);
                    }
                }
            } else {
                JsValue::undefined()
            };

            if vm.job_queue.record_cpu(t0.elapsed()) {
                vm.tainted = true;
                bail!(
                    "billing script '{}' exceeded {}ms CPU budget",
                    unit.id,
                    cpu_limit.as_millis()
                );
            }

            let is_promise = promise_val
                .as_object()
                .is_some_and(|obj| JsPromise::from_object(obj.clone()).is_ok());
            if is_promise
                && let Err(e) =
                    resolve_js_promise(&mut vm.boa, &vm.job_queue, promise_val, cpu_limit).await
            {
                vm.tainted = true;
                return Err(e);
            }
            Ok(())
        }
        .await;
        if let Some(item) = &mut invocation {
            item.finish(
                outcome.is_ok(),
                outcome
                    .as_ref()
                    .err()
                    .map(crate::script_logs::classify_error),
            );
        }
        outcome?;
    }

    drop(slot_guard);
    release_warm_vm(vm);
    let draft = draft_rc.borrow().clone();
    finalize_billing_draft(draft, input)
}

/// Finalizes the accumulated `DraftBuffer` into exact `Decimal` totals and 5-bucket details.
fn finalize_billing_draft(
    draft: DraftBuffer,
    input: &BillingInput,
) -> Result<BillingExecutionOutput> {
    let mut input_amt = Decimal::ZERO;
    let mut output_amt = Decimal::ZERO;
    let mut cache_read_amt = Decimal::ZERO;
    let mut cache_write_amt = Decimal::ZERO;
    let mut other_amt = Decimal::ZERO;
    let mut total_amt = Decimal::ZERO;

    for item in &draft.items {
        let amt = parse_non_negative_decimal(&item.amount).with_context(|| {
            format!(
                "invalid billing item '{}' amount '{}'",
                item.label, item.amount
            )
        })?;
        total_amt = total_amt
            .checked_add(amt)
            .ok_or_else(|| anyhow!("billing total overflow"))?;
        match item.kind {
            CostItemKind::Input => {
                input_amt = input_amt
                    .checked_add(amt)
                    .ok_or_else(|| anyhow!("input amount overflow"))?;
            }
            CostItemKind::Output => {
                output_amt = output_amt
                    .checked_add(amt)
                    .ok_or_else(|| anyhow!("output amount overflow"))?;
            }
            CostItemKind::CacheRead => {
                cache_read_amt = cache_read_amt
                    .checked_add(amt)
                    .ok_or_else(|| anyhow!("cache read amount overflow"))?;
            }
            CostItemKind::CacheWrite => {
                cache_write_amt = cache_write_amt
                    .checked_add(amt)
                    .ok_or_else(|| anyhow!("cache write amount overflow"))?;
            }
            CostItemKind::Other => {
                other_amt = other_amt
                    .checked_add(amt)
                    .ok_or_else(|| anyhow!("other amount overflow"))?;
            }
        }
    }

    let has_items = !draft.items.is_empty();
    let status = if let Some(explicit) = draft.status {
        explicit
    } else if !has_items {
        "unpriced".to_string()
    } else if input.tokens.source == "fallback_estimated" || input.interrupted {
        "estimated".to_string()
    } else {
        "priced".to_string()
    };

    let currency = draft.currency.map(|c| c.trim().to_ascii_uppercase());
    if let Some(curr) = &currency
        && (curr.len() != 3 || !curr.bytes().all(|b| b.is_ascii_uppercase()))
    {
        bail!("invalid billing currency '{curr}' (must be 3-letter ISO code)");
    }

    let amount = match status.as_str() {
        "unpriced" => None,
        "free" => Some(Decimal::ZERO),
        _ if has_items => {
            if currency.is_none() {
                bail!("billing items were added without calling b.draft.setCurrency(...)");
            }
            Some(total_amt)
        }
        _ => None,
    };

    let details = json!({
        "items": draft.items,
        "meta": draft.meta,
        "inputAmount": input_amt.normalize().to_string(),
        "outputAmount": output_amt.normalize().to_string(),
        "cacheReadAmount": cache_read_amt.normalize().to_string(),
        "cacheWriteAmount": cache_write_amt.normalize().to_string(),
        "otherAmount": other_amt.normalize().to_string(),
    });

    Ok(BillingExecutionOutput {
        amount,
        currency,
        status,
        details,
        usage_override: draft.usage_override,
    })
}
