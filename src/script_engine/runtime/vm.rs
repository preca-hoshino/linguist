//! Warm Boa VM lifecycle and asynchronous Promise job queue.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use anyhow::{Result, anyhow};
use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsObject, JsString, JsValue, Source};

use crate::config::ScriptEngineConfig;
use crate::script_engine::compiler::host_hooks_for_mb;

use super::HOST_SLOTS;
use super::billing_host::register_linguist_globals;

pub(super) mod execution;
pub(super) use execution::{
    run_billing_chain_local, run_inspector_op_local, run_lifecycle_hook_local,
};
mod job_queue;
pub(super) use job_queue::TokioJobQueue;

thread_local! {
    /// Per-worker pool of warm reusable Boa VMs.
    static WARM_VM_POOL: RefCell<Vec<WarmBoaVm>> = const { RefCell::new(Vec::new()) };
}

/// Cached compiled JS module factory inside a `WarmBoaVm`.
pub(super) struct CachedJsFactory {
    /// Compiled `__linguist_module` factory function.
    pub(super) factory: JsObject,
}

/// Reusable Boa VM instance with pre-registered `linguist` globals, frozen built-in prototypes,
/// and per-`compile_id` factory cache.
pub(super) struct WarmBoaVm {
    /// Underlying Boa JS context.
    pub(super) boa: Context,
    /// Shared async job queue.
    pub(super) job_queue: Rc<TokioJobQueue>,
    /// Cached `__linguist_module` factories keyed by `CompiledScriptUnit::compile_id`.
    pub(super) factories: HashMap<u64, CachedJsFactory>,
    /// Clean baseline global property keys snapshot.
    pub(super) clean_globals: HashSet<JsString>,
    /// Number of invocations served by this VM (recycled periodically to bound GC heap).
    pub(super) invocations: u64,
    /// Whether an unhandled error/timeout tainted this VM.
    pub(super) tainted: bool,
}

impl WarmBoaVm {
    /// Builds a fresh `WarmBoaVm`, registers `linguist` globals, and freezes built-in prototypes.
    pub(super) fn new(config: &ScriptEngineConfig) -> Result<Self> {
        let cpu_limit = Duration::from_millis(config.timeout_ms.max(1));
        let job_queue = Rc::new(TokioJobQueue::new(cpu_limit));
        let mut boa = boa_engine::context::ContextBuilder::new()
            .host_hooks(host_hooks_for_mb(config.memory_limit_mb))
            .job_queue(Rc::clone(&job_queue))
            .build()
            .map_err(|err| anyhow!("failed to initialize Boa JS context: {err}"))?;

        let limits = boa.runtime_limits_mut();
        limits.set_loop_iteration_limit(50_000);
        limits.set_recursion_limit(256);
        limits.set_stack_size_limit(8_192);

        register_linguist_globals(&mut boa, 0)?;

        // Freeze standard prototypes so user scripts cannot pollute them across invocations.
        let freeze_code = b"
            for (const proto of [
                Object.prototype,
                Array.prototype,
                Function.prototype,
                String.prototype,
                Number.prototype,
                Boolean.prototype,
                Promise.prototype
            ]) {
                if (proto) Object.freeze(proto);
            }
        ";
        if let Ok(script) =
            boa_engine::Script::parse(Source::from_bytes(freeze_code), None, &mut boa)
        {
            let _ = script.evaluate(&mut boa);
        }

        let mut clean_globals = HashSet::new();
        if let Ok(keys) = boa.global_object().own_property_keys(&mut boa) {
            for k in keys {
                if let PropertyKey::String(s) = k {
                    clean_globals.insert(s);
                }
            }
        }

        Ok(Self {
            boa,
            job_queue,
            factories: HashMap::new(),
            clean_globals,
            invocations: 0,
            tainted: false,
        })
    }

    /// Resets job queue budget and active slot ID before an invocation.
    pub(super) fn prepare(&mut self, slot_id: u64, cpu_limit: Duration) {
        self.job_queue.reset(cpu_limit);
        self.boa.insert_data(slot_id);
    }

    /// Compiles (on cache miss) and instantiates `__linguist_module()` for `compile_id`.
    pub(super) fn instantiate_module(
        &mut self,
        compile_id: u64,
        js_code: &str,
    ) -> Result<JsObject> {
        if compile_id != 0
            && let Some(cached) = self.factories.get(&compile_id)
        {
            let factory = cached.factory.clone();
            let res = factory
                .call(&JsValue::undefined(), &[], &mut self.boa)
                .map_err(|err| anyhow!("script module instantiation error: {err}"))?;
            return res
                .as_object()
                .cloned()
                .ok_or_else(|| anyhow!("__linguist_module did not return an object"));
        }

        let src = format!("{js_code}\n__linguist_module;");
        let script =
            boa_engine::Script::parse(Source::from_bytes(src.as_bytes()), None, &mut self.boa)
                .map_err(|err| anyhow!("script syntax error: {err}"))?;
        let factory_val = script
            .evaluate(&mut self.boa)
            .map_err(|err| anyhow!("script runtime error: {err}"))?;
        let factory = factory_val
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("missing __linguist_module factory"))?;

        if compile_id != 0 {
            if self.factories.len() > 512 {
                self.factories.clear();
            }
            self.factories.insert(
                compile_id,
                CachedJsFactory {
                    factory: factory.clone(),
                },
            );
        }

        let res = factory
            .call(&JsValue::undefined(), &[], &mut self.boa)
            .map_err(|err| anyhow!("script module instantiation error: {err}"))?;
        res.as_object()
            .cloned()
            .ok_or_else(|| anyhow!("__linguist_module did not return an object"))
    }

    /// Cleans any user-added global properties after an invocation.
    pub(super) fn cleanup_globals(&mut self) {
        let Ok(keys) = self.boa.global_object().own_property_keys(&mut self.boa) else {
            self.tainted = true;
            return;
        };
        let global = self.boa.global_object();
        for key in keys {
            if let PropertyKey::String(ref s) = key
                && !self.clean_globals.contains(s)
                && global.delete_property_or_throw(key, &mut self.boa).is_err()
            {
                self.tainted = true;
                return;
            }
        }
    }
}

/// Acquires a warm Boa VM from the current worker thread's pool or constructs a new one.
pub(super) fn acquire_warm_vm(config: &ScriptEngineConfig) -> Result<WarmBoaVm> {
    let pooled = WARM_VM_POOL.with(|pool| pool.borrow_mut().pop());
    match pooled {
        Some(vm) => Ok(vm),
        None => WarmBoaVm::new(config),
    }
}

/// Returns a clean `WarmBoaVm` to the current worker thread's pool (max 4 cached VMs).
pub(super) fn release_warm_vm(mut vm: WarmBoaVm) {
    vm.invocations = vm.invocations.saturating_add(1);
    if vm.tainted || vm.invocations >= 1000 || !vm.job_queue.is_idle() {
        return;
    }
    vm.cleanup_globals();
    let _ = vm.boa.remove_data::<u64>();
    if vm.tainted || !vm.job_queue.is_idle() {
        return;
    }
    WARM_VM_POOL.with(|pool| {
        let mut guard = pool.borrow_mut();
        if guard.len() < 4 {
            guard.push(vm);
        }
    });
}

/// Next monotonic slot ID.
pub(super) static NEXT_SLOT_ID: AtomicU64 = AtomicU64::new(1);

/// RAII guard removing a thread-local `HostInvocationSlot` on drop.
pub(super) struct SlotGuard(pub(super) u64);

impl Drop for SlotGuard {
    fn drop(&mut self) {
        HOST_SLOTS.with(|map| {
            map.borrow_mut().remove(&self.0);
        });
    }
}
