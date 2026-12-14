//! Registered lifecycle hook execution in a warm Boa VM.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{JsValue, js_string};
use serde_json::Value;

use crate::script_engine::compiler::{HOOK_SPECS, HookPhase};

use super::super::super::HttpContext;
use super::super::super::types::DraftBuffer;
use super::super::{acquire_warm_vm, release_warm_vm};
use super::{register_slot, resolve_js_promise};
use std::cell::RefCell;
use std::rc::Rc;

/// Executes a single registered v2 lifecycle hook inside a warm Boa VM.
pub(crate) async fn run_lifecycle_hook_local(
    compile_id: u64,
    js_code: &str,
    hook: &str,
    kv_scope: &str,
    input: &Value,
    http: HttpContext,
) -> Result<Option<Value>> {
    let spec = HOOK_SPECS
        .iter()
        .find(|spec| spec.name == hook)
        .ok_or_else(|| anyhow!("unregistered lifecycle hook '{hook}'"))?;
    let cpu_limit = Duration::from_millis(http.config.timeout_ms.max(1));
    let (slot_id, slot_guard) = register_slot(
        http.clone(),
        vec![compile_id],
        kv_scope.to_string(),
        Rc::new(RefCell::new(DraftBuffer::default())),
        http.config.max_http_calls_per_stage,
        http.config.net_timeout_ms.max(100),
        spec.phase != HookPhase::ResponseHeaders
            && spec.phase != HookPhase::Response
            && spec.phase != HookPhase::StreamEvent,
    );

    let mut vm = acquire_warm_vm(&http.config)?;
    vm.prepare(slot_id, cpu_limit);
    let module_obj = vm.instantiate_module(compile_id, js_code)?;
    let hook_fn = module_obj
        .get(js_string!(hook), &mut vm.boa)
        .map_err(|err| anyhow!("failed reading lifecycle hook '{hook}': {err}"))?;
    let Some(callable) = hook_fn.as_callable() else {
        vm.tainted = true;
        bail!("registered lifecycle hook '{hook}' is not callable");
    };
    let input_value = JsValue::from_json(input, &mut vm.boa)
        .map_err(|err| anyhow!("failed converting lifecycle context: {err}"))?;
    let started = Instant::now();
    let returned = callable
        .call(
            &JsValue::undefined(),
            std::slice::from_ref(&input_value),
            &mut vm.boa,
        )
        .map_err(|err| anyhow!("lifecycle hook '{hook}' runtime error: {err}"))?;
    if vm.job_queue.record_cpu(started.elapsed()) {
        vm.tainted = true;
        bail!(
            "lifecycle hook '{hook}' exceeded {}ms CPU budget",
            cpu_limit.as_millis()
        );
    }
    let resolved = if returned
        .as_object()
        .is_some_and(|obj| JsPromise::from_object(obj.clone()).is_ok())
    {
        if !spec.is_async {
            vm.tainted = true;
            bail!("synchronous lifecycle hook '{hook}' returned a Promise");
        }
        resolve_js_promise(&mut vm.boa, &vm.job_queue, returned, cpu_limit).await?
    } else {
        if spec.is_async {
            vm.tainted = true;
            bail!("asynchronous lifecycle hook '{hook}' did not return a Promise");
        }
        returned
    };
    let output = if resolved.is_null_or_undefined() {
        None
    } else {
        Some(
            resolved
                .to_json(&mut vm.boa)
                .map_err(|err| anyhow!("hook '{hook}' result is not JSON-serializable: {err}"))?,
        )
    };
    drop(slot_guard);
    release_warm_vm(vm);
    Ok(output)
}
