//! Shared Promise resolution and hook execution exports.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use boa_engine::builtins::promise::PromiseState;
use boa_engine::object::builtins::JsPromise;
use boa_engine::{Context, JsValue};

use super::super::types::DraftBuffer;
use super::super::{HOST_SLOTS, HostInvocationSlot, HttpContext};
use super::{NEXT_SLOT_ID, SlotGuard, TokioJobQueue};

mod billing;
mod lifecycle;

pub(crate) use billing::run_billing_chain_local;
pub(crate) use lifecycle::run_lifecycle_hook_local;

/// Registers invocation-scoped host state and returns its cleanup guard.
pub(super) fn register_slot(
    http: HttpContext,
    cache_scope: Vec<u64>,
    kv_scope: String,
    draft: Rc<RefCell<DraftBuffer>>,
    max_http_calls: usize,
    default_net_timeout_ms: u64,
    allow_network: bool,
) -> (u64, SlotGuard) {
    let slot_id = NEXT_SLOT_ID.fetch_add(1, Ordering::Relaxed);
    let guard = SlotGuard(slot_id);
    let slot = HostInvocationSlot {
        draft,
        http,
        cache_scope: Arc::from(cache_scope),
        kv_scope,
        http_calls_used: Rc::new(AtomicUsize::new(0)),
        max_http_calls,
        default_net_timeout_ms,
        allow_network,
    };
    HOST_SLOTS.with(|map| {
        map.borrow_mut().insert(slot_id, slot);
    });
    (slot_id, guard)
}

/// Awaits a `JsPromise` using `TokioJobQueue::run_jobs_async` and returns the fulfilled value.
async fn resolve_js_promise(
    boa: &mut Context,
    job_queue: &TokioJobQueue,
    promise_val: JsValue,
    cpu_limit: Duration,
) -> Result<JsValue> {
    boa.run_jobs_async().await;
    if job_queue.cpu_timed_out.get() {
        bail!(
            "script CPU execution exceeded {}ms budget",
            cpu_limit.as_millis()
        );
    }

    if let Some(obj) = promise_val.as_object()
        && let Ok(promise) = JsPromise::from_object(obj.clone())
    {
        return match promise.state() {
            PromiseState::Fulfilled(val) => Ok(val),
            PromiseState::Rejected(err_val) => {
                let msg = err_val.to_string(boa).map_or_else(
                    |_| "unknown JS rejection".to_string(),
                    |s| s.to_std_string_escaped(),
                );
                bail!("script rejected: {msg}")
            }
            PromiseState::Pending => bail!("script returned an unresolved Promise"),
        };
    }

    Ok(promise_val)
}
