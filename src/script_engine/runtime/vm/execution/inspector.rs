//! 3-Pass Unity-style Inspector execution (`init`, `render`, `change`, `click`, `reset`, `validate`)
//! inside a warm Boa VM with per-phase capability gating.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{JsObject, JsValue, js_string};
use serde_json::{Map, Value, json};

use crate::models::{InspectorFieldMessage, ScriptSecretMap};
use crate::script_engine::compiler::ScriptScope;
use crate::script_engine::inspector::builder::{
    InspectorBuildState, build_inspector_ctx_object, build_ui_js_object, clear_inspector_slot_key,
    register_inspector_slot,
};
use crate::script_engine::inspector::path::write_js_config_path;
use crate::script_engine::inspector::{
    InspectorExecutionResult, UiToast, UiTone, parse_validate_result, validate_config_size,
};

use super::super::super::types::DraftBuffer;
use super::super::super::{HOST_SLOTS, HttpContext};
use super::super::{acquire_warm_vm, release_warm_vm};
use super::{register_slot, resolve_js_promise};

/// Editor interaction operation executed on a warm Boa VM.
#[derive(Debug, Clone)]
pub enum InspectorOp {
    /// Initial dialog mount (`onInspectorInit` -> `onInspector`).
    Init,
    /// Pure layout render (`onInspector`).
    Render,
    /// Control value or tab change (Pass 1 collect -> Pass 2 `onChange` -> Pass 3 re-render).
    Change {
        /// Bound control key (or `__tab:<id>` for unbound tab containers).
        key: String,
        /// Previous value prior to change.
        old_value: Value,
        /// Next value submitted by the frontend.
        new_value: Value,
    },
    /// Action button click (Pass 1 collect -> Pass 2 async `onClick` -> Pass 3 re-render).
    Click {
        /// Stable button identifier.
        control_id: String,
    },
    /// Reset config to defaults (`onInspectorReset` or default-fill pass).
    Reset,
    /// Explicit configuration validation (`onInspector` -> `onValidate`).
    Validate,
}

/// Complete worker job input for executing one Inspector operation.
#[derive(Debug, Clone)]
pub struct InspectorJobInput {
    /// Monotonic compile ID (`0` for unsaved drafts so warm VM factory cache is not polluted).
    pub compile_id: u64,
    /// Compiled JS module factory source.
    pub js_code: String,
    /// Registered hook names exported by this unit.
    pub hooks: Vec<String>,
    /// Isolated KV namespace (entity ID or temporary draft scope).
    pub kv_scope: String,
    /// Owning entity scope.
    pub scope: ScriptScope,
    /// Declared schema version (`configVersion`).
    pub config_version: i32,
    /// Persisted schema version of incoming `config`.
    pub stored_config_version: i32,
    /// Current non-sensitive config object.
    pub config: Map<String, Value>,
    /// Current ephemeral session `uiState`.
    pub ui_state: Map<String, Value>,
    /// Active unbound tab selections (`tabId -> panelId`).
    pub active_tabs: BTreeMap<String, String>,
    /// Secret keys known to be persisted (for `ctx.hasSecret`).
    pub stored_secret_keys: Vec<String>,
    /// Decrypted secrets accessible only inside button `onClick` callbacks.
    pub resolved_secrets: ScriptSecretMap,
    /// Sanitized base context JSON (`scope`, `mode`, `entity`, `script`, `errors`).
    pub base_context: Value,
    /// Requested Inspector operation.
    pub op: InspectorOp,
}

/// Toggles capability flags on an active `HOST_SLOTS` entry between 3-Pass stages.
fn set_slot_capabilities(
    slot_id: u64,
    allow_network: bool,
    allow_kv_write: bool,
    allow_secrets: bool,
) {
    HOST_SLOTS.with(|map| {
        if let Some(slot) = map.borrow().get(&slot_id) {
            slot.allow_network.set(allow_network);
            slot.allow_kv_write.set(allow_kv_write);
            slot.allow_secrets.set(allow_secrets);
        }
    });
}

/// Updates the `script_config` snapshot exposed to `linguist.config.*` on the active host slot.
fn sync_slot_config(slot_id: u64, cfg: &Map<String, Value>) {
    HOST_SLOTS.with(|map| {
        if let Some(slot) = map.borrow().get(&slot_id) {
            *slot.script_config.borrow_mut() = Arc::new(cfg.clone());
        }
    });
}

/// Builds a fresh context JSON snapshot reflecting the latest `uiState`.
fn context_with_ui_state(base: &Value, ui_state: &Map<String, Value>) -> Value {
    let mut obj = base.as_object().cloned().unwrap_or_default();
    obj.insert("uiState".to_string(), Value::Object(ui_state.clone()));
    Value::Object(obj)
}

/// Attaches live `config` and `ui` references onto a callback's `ctx` object.
fn attach_callback_handles(
    ctx_obj: &JsObject,
    config_obj: &JsObject,
    ui_obj: &JsObject,
    boa: &mut boa_engine::Context,
) -> Result<()> {
    ctx_obj
        .set(js_string!("config"), config_obj.clone(), false, boa)
        .map_err(|e| anyhow!("failed attaching ctx.config: {e}"))?;
    ctx_obj
        .set(js_string!("ui"), ui_obj.clone(), false, boa)
        .map_err(|e| anyhow!("failed attaching ctx.ui: {e}"))?;
    Ok(())
}

/// Executes one Inspector operation inside a warm Boa VM using strict 3-Pass isolation.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run_inspector_op_local(
    input: InspectorJobInput,
    http: HttpContext,
) -> Result<InspectorExecutionResult> {
    validate_config_size(&input.config)?;
    let sync_cpu_limit = Duration::from_millis(http.config.timeout_ms.clamp(50, 500));
    let async_cpu_limit = Duration::from_millis(http.config.timeout_ms.max(100));

    let (slot_id, slot_guard) = register_slot(
        http.clone(),
        vec![input.compile_id],
        input.kv_scope.clone(),
        Rc::new(RefCell::new(DraftBuffer::default())),
        Arc::new(input.config.clone()),
        input.resolved_secrets.clone(),
        http.config.max_http_calls_per_stage,
        http.config.net_timeout_ms.max(100),
        false,
        false,
        false,
    );

    let mut vm = acquire_warm_vm(&http.config)?;
    vm.prepare(slot_id, async_cpu_limit);

    let module_obj = match vm.instantiate_module(input.compile_id, &input.js_code) {
        Ok(m) => m,
        Err(err) => {
            vm.tainted = true;
            drop(slot_guard);
            release_warm_vm(vm);
            return Err(err);
        }
    };

    let has_hook = |name: &str| input.hooks.iter().any(|h| h == name);
    let mut working_config = input.config.clone();

    // Step 0: Run `onConfigMigrate` if version lags declared `configVersion`.
    if has_hook("onConfigMigrate") && input.stored_config_version < input.config_version {
        let mig_fn = module_obj
            .get(js_string!("onConfigMigrate"), &mut vm.boa)
            .map_err(|e| anyhow!("failed reading onConfigMigrate: {e}"))?;
        if let Some(callable) = mig_fn.as_callable() {
            let mig_input = json!({
                "fromVersion": input.stored_config_version,
                "toVersion": input.config_version,
                "config": working_config,
                "scope": input.scope.as_str(),
            });
            let arg = JsValue::from_json(&mig_input, &mut vm.boa)
                .map_err(|e| anyhow!("failed serializing migrate input: {e}"))?;
            let res = callable
                .call(&JsValue::undefined(), &[arg], &mut vm.boa)
                .map_err(|e| anyhow!("onConfigMigrate runtime error: {e}"))?;
            if !res.is_null_or_undefined() {
                let json_val = res
                    .to_json(&mut vm.boa)
                    .map_err(|e| anyhow!("onConfigMigrate result is not JSON: {e}"))?;
                let Some(map) = json_val.as_object() else {
                    vm.tainted = true;
                    drop(slot_guard);
                    release_warm_vm(vm);
                    bail!("onConfigMigrate must return a plain object");
                };
                validate_config_size(map)?;
                working_config.clone_from(map);
            }
        }
    }

    sync_slot_config(slot_id, &working_config);
    let stored_secrets_set: HashSet<String> = input.stored_secret_keys.iter().cloned().collect();

    let cfg_js_obj = json_map_to_js_object(&working_config, &mut vm.boa)?;
    let build_state = InspectorBuildState::new(
        cfg_js_obj.clone(),
        input.ui_state.clone(),
        input.active_tabs.clone(),
        stored_secrets_set,
        false,
    );
    let (state_rc, inspector_guard) = register_inspector_slot(&mut vm.boa, build_state);
    let ui_obj = build_ui_js_object(&mut vm.boa);

    let outcome: Result<InspectorExecutionResult> = async {
        let mut errors: Vec<InspectorFieldMessage> = Vec::new();
        let mut warnings: Vec<InspectorFieldMessage> = Vec::new();
        let mut stale = false;

        match input.op {
            InspectorOp::Init => {
                if has_hook("onInspectorInit") {
                    let init_fn = module_obj
                        .get(js_string!("onInspectorInit"), &mut vm.boa)
                        .map_err(|e| anyhow!("failed reading onInspectorInit: {e}"))?;
                    if let Some(callable) = init_fn.as_callable() {
                        set_slot_capabilities(slot_id, true, true, false);
                        state_rc.borrow_mut().allow_feedback = true;
                        let ctx_json =
                            context_with_ui_state(&input.base_context, &state_rc.borrow().ui_state);
                        let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;
                        let live_cfg = state_rc.borrow().config_obj.clone();
                        attach_callback_handles(&ctx_obj, &live_cfg, &ui_obj, &mut vm.boa)?;
                        vm.job_queue.reset(async_cpu_limit);
                        let t0 = Instant::now();
                        let ret = callable
                            .call(
                                &JsValue::undefined(),
                                &[ctx_obj.into(), ui_obj.clone().into()],
                                &mut vm.boa,
                            )
                            .map_err(|e| anyhow!("onInspectorInit runtime error: {e}"))?;
                        if vm.job_queue.record_cpu(t0.elapsed()) {
                            vm.tainted = true;
                            bail!("onInspectorInit exceeded CPU budget");
                        }
                        if ret
                            .as_object()
                            .is_some_and(|o| JsPromise::from_object(o.clone()).is_ok())
                        {
                            resolve_js_promise(&mut vm.boa, &vm.job_queue, ret, async_cpu_limit)
                                .await?;
                        }
                        state_rc.borrow_mut().allow_feedback = false;
                        set_slot_capabilities(slot_id, false, false, false);
                    }
                }
                if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                }
            }
            InspectorOp::Render => {
                if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                }
            }
            InspectorOp::Change {
                key,
                old_value,
                new_value,
            } => {
                // Pass 1: Collect triggering control's `onChange` callback against previous config.
                let change_cb = if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                    state_rc.borrow().change_callbacks.get(&key).cloned()
                } else {
                    None
                };

                // Apply incoming value mutation IN-PLACE on the live `config_obj` so closures captured in Pass 1 see it.
                if let Some(tab_id) = key.strip_prefix("__tab:") {
                    if let Some(next_tab) = new_value.as_str() {
                        state_rc
                            .borrow_mut()
                            .active_tabs
                            .insert(tab_id.to_string(), next_tab.to_string());
                    }
                } else {
                    let live_cfg = state_rc.borrow().config_obj.clone();
                    let new_js = JsValue::from_json(&new_value, &mut vm.boa)
                        .map_err(|e| anyhow!("failed converting new value for '{key}': {e}"))?;
                    write_js_config_path(&live_cfg, &key, new_js, &mut vm.boa)
                        .map_err(|e| anyhow!("invalid change key '{key}': {e}"))?;
                    let cfg = extract_js_config(&state_rc, &mut vm.boa)?;
                    validate_config_size(&cfg)?;
                    sync_slot_config(slot_id, &cfg);
                }

                // Pass 2: Execute inline `onChange(newValue, oldValue, ctx)` if registered.
                if let Some(cb) = change_cb {
                    set_slot_capabilities(slot_id, false, true, false);
                    state_rc.borrow_mut().allow_feedback = true;
                    let new_js = JsValue::from_json(&new_value, &mut vm.boa)
                        .map_err(|e| anyhow!("failed converting new value: {e}"))?;
                    let old_js = JsValue::from_json(&old_value, &mut vm.boa)
                        .map_err(|e| anyhow!("failed converting old value: {e}"))?;
                    let ctx_json =
                        context_with_ui_state(&input.base_context, &state_rc.borrow().ui_state);
                    let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;
                    let live_cfg = state_rc.borrow().config_obj.clone();
                    attach_callback_handles(&ctx_obj, &live_cfg, &ui_obj, &mut vm.boa)?;
                    vm.job_queue.reset(async_cpu_limit);
                    let t0 = Instant::now();
                    let ret = cb
                        .call(
                            &JsValue::undefined(),
                            &[new_js, old_js, ctx_obj.into()],
                            &mut vm.boa,
                        )
                        .map_err(|e| anyhow!("onChange('{key}') runtime error: {e}"))?;
                    if vm.job_queue.record_cpu(t0.elapsed()) {
                        vm.tainted = true;
                        bail!("onChange('{key}') exceeded CPU budget");
                    }
                    if ret
                        .as_object()
                        .is_some_and(|o| JsPromise::from_object(o.clone()).is_ok())
                    {
                        resolve_js_promise(&mut vm.boa, &vm.job_queue, ret, async_cpu_limit)
                            .await?;
                    }
                    state_rc.borrow_mut().allow_feedback = false;
                    set_slot_capabilities(slot_id, false, false, false);
                    let after_cfg = extract_js_config(&state_rc, &mut vm.boa)?;
                    validate_config_size(&after_cfg)?;
                    sync_slot_config(slot_id, &after_cfg);
                }

                // Pass 3: Re-render full UI tree with updated config & uiState.
                if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                }
            }
            InspectorOp::Click { control_id } => {
                // Pass 1: Locate click callback on current state.
                let click_cb = if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                    state_rc.borrow().click_callbacks.get(&control_id).cloned()
                } else {
                    None
                };

                if let Some(cb) = click_cb {
                    // Pass 2: Execute button onClick with full action capabilities (`http`, `kv`, `secrets`).
                    set_slot_capabilities(slot_id, true, true, true);
                    state_rc.borrow_mut().allow_feedback = true;
                    let ctx_json =
                        context_with_ui_state(&input.base_context, &state_rc.borrow().ui_state);
                    let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;
                    let live_cfg = state_rc.borrow().config_obj.clone();
                    attach_callback_handles(&ctx_obj, &live_cfg, &ui_obj, &mut vm.boa)?;
                    vm.job_queue.reset(async_cpu_limit);
                    let t0 = Instant::now();
                    let ret = cb
                        .call(&JsValue::undefined(), &[ctx_obj.into()], &mut vm.boa)
                        .map_err(|e| {
                            anyhow!("button('{control_id}') onClick runtime error: {e}")
                        })?;
                    if vm.job_queue.record_cpu(t0.elapsed()) {
                        vm.tainted = true;
                        bail!("button('{control_id}') onClick exceeded CPU budget");
                    }
                    if ret
                        .as_object()
                        .is_some_and(|o| JsPromise::from_object(o.clone()).is_ok())
                    {
                        resolve_js_promise(&mut vm.boa, &vm.job_queue, ret, async_cpu_limit)
                            .await?;
                    }
                    state_rc.borrow_mut().allow_feedback = false;
                    set_slot_capabilities(slot_id, false, false, false);
                    let after_cfg = extract_js_config(&state_rc, &mut vm.boa)?;
                    validate_config_size(&after_cfg)?;
                    sync_slot_config(slot_id, &after_cfg);

                    // Pass 3: Re-render UI reflecting mutations/KV changes.
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                } else {
                    stale = true;
                    state_rc.borrow_mut().toasts.push(UiToast {
                        message: "控件状态已变更，已自动刷新界面".to_string(),
                        tone: UiTone::Warning,
                    });
                }
            }
            InspectorOp::Reset => {
                let next_cfg = if has_hook("onInspectorReset") {
                    let reset_fn = module_obj
                        .get(js_string!("onInspectorReset"), &mut vm.boa)
                        .map_err(|e| anyhow!("failed reading onInspectorReset: {e}"))?;
                    if let Some(callable) = reset_fn.as_callable() {
                        let ctx_json =
                            context_with_ui_state(&input.base_context, &state_rc.borrow().ui_state);
                        let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;
                        let ret = callable
                            .call(&JsValue::undefined(), &[ctx_obj.into()], &mut vm.boa)
                            .map_err(|e| anyhow!("onInspectorReset runtime error: {e}"))?;
                        if ret.is_null_or_undefined() {
                            Map::new()
                        } else {
                            let val = ret
                                .to_json(&mut vm.boa)
                                .map_err(|e| anyhow!("onInspectorReset result is not JSON: {e}"))?;
                            let Some(obj) = val.as_object() else {
                                bail!("onInspectorReset must return a plain object");
                            };
                            validate_config_size(obj)?;
                            obj.clone()
                        }
                    } else {
                        Map::new()
                    }
                } else {
                    Map::new()
                };
                state_rc.borrow_mut().config_obj = json_map_to_js_object(&next_cfg, &mut vm.boa)?;
                sync_slot_config(slot_id, &next_cfg);
                if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                }
            }
            InspectorOp::Validate => {
                if has_hook("onInspector") {
                    run_render_pass(
                        &mut vm,
                        &module_obj,
                        &ui_obj,
                        &state_rc,
                        &input.base_context,
                        slot_id,
                        sync_cpu_limit,
                    )?;
                }
                if has_hook("onValidate") {
                    let val_fn = module_obj
                        .get(js_string!("onValidate"), &mut vm.boa)
                        .map_err(|e| anyhow!("failed reading onValidate: {e}"))?;
                    if let Some(callable) = val_fn.as_callable() {
                        let cfg_obj = state_rc.borrow().config_obj.clone();
                        let ctx_json =
                            context_with_ui_state(&input.base_context, &state_rc.borrow().ui_state);
                        let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;
                        let ret = callable
                            .call(
                                &JsValue::undefined(),
                                &[cfg_obj.into(), ctx_obj.into()],
                                &mut vm.boa,
                            )
                            .map_err(|e| anyhow!("onValidate runtime error: {e}"))?;
                        if !ret.is_null_or_undefined() {
                            let raw = ret
                                .to_json(&mut vm.boa)
                                .map_err(|e| anyhow!("onValidate result is not JSON: {e}"))?;
                            let (_valid, errs, warns, normalized) = parse_validate_result(&raw)?;
                            errors = errs;
                            warnings = warns;
                            if let Some(norm) = normalized {
                                state_rc.borrow_mut().config_obj =
                                    json_map_to_js_object(&norm, &mut vm.boa)?;
                                sync_slot_config(slot_id, &norm);
                                if has_hook("onInspector") {
                                    run_render_pass(
                                        &mut vm,
                                        &module_obj,
                                        &ui_obj,
                                        &state_rc,
                                        &input.base_context,
                                        slot_id,
                                        sync_cpu_limit,
                                    )?;
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut final_config = extract_js_config(&state_rc, &mut vm.boa)?;
        let st = state_rc.borrow();
        // Scrub any secret keys from plaintext config.
        for sk in &st.declared_secret_keys {
            final_config.remove(sk);
        }
        validate_config_size(&final_config)?;

        Ok(InspectorExecutionResult {
            tree: st.take_tree(),
            config: final_config,
            config_version: input.config_version,
            ui_state: st.ui_state.clone(),
            active_tabs: st.active_tabs.clone(),
            secret_keys: st.declared_secret_keys.clone(),
            errors,
            warnings,
            toasts: st.toasts.clone(),
            modal: st.modal.clone(),
            stale,
        })
    }
    .await;

    drop(inspector_guard);
    clear_inspector_slot_key(&mut vm.boa);
    drop(slot_guard);
    if outcome.is_err() {
        vm.tainted = true;
    }
    release_warm_vm(vm);
    outcome
}

/// Runs one synchronous `onInspector(ui, config, ctx)` pass under strict read-only capability bounds.
fn run_render_pass(
    vm: &mut super::super::WarmBoaVm,
    module_obj: &JsObject,
    ui_obj: &JsObject,
    state_rc: &Rc<RefCell<InspectorBuildState>>,
    base_context: &Value,
    slot_id: u64,
    cpu_limit: Duration,
) -> Result<()> {
    set_slot_capabilities(slot_id, false, false, false);
    state_rc.borrow_mut().reset_for_render();
    state_rc.borrow_mut().allow_feedback = false;

    let insp_fn = module_obj
        .get(js_string!("onInspector"), &mut vm.boa)
        .map_err(|e| anyhow!("failed reading onInspector: {e}"))?;
    let Some(callable) = insp_fn.as_callable() else {
        bail!("exported onInspector is not callable");
    };

    let cfg_obj = state_rc.borrow().config_obj.clone();
    let ctx_json = context_with_ui_state(base_context, &state_rc.borrow().ui_state);
    let ctx_obj = build_inspector_ctx_object(&mut vm.boa, &ctx_json)?;

    vm.job_queue.reset(cpu_limit);
    let started = Instant::now();
    let returned = callable
        .call(
            &JsValue::undefined(),
            &[ui_obj.clone().into(), cfg_obj.into(), ctx_obj.into()],
            &mut vm.boa,
        )
        .map_err(|e| anyhow!("onInspector runtime error: {e}"))?;
    if vm.job_queue.record_cpu(started.elapsed()) {
        vm.tainted = true;
        bail!(
            "onInspector exceeded {}ms CPU budget",
            cpu_limit.as_millis()
        );
    }
    if returned
        .as_object()
        .is_some_and(|o| JsPromise::from_object(o.clone()).is_ok())
    {
        vm.tainted = true;
        bail!("onInspector must be synchronous (returned a Promise)");
    }
    Ok(())
}

/// Converts a `serde_json::Map` into a fresh Boa `JsObject`.
fn json_map_to_js_object(
    map: &Map<String, Value>,
    boa: &mut boa_engine::Context,
) -> Result<JsObject> {
    let val = JsValue::from_json(&Value::Object(map.clone()), boa)
        .map_err(|e| anyhow!("failed converting config object to JS: {e}"))?;
    val.as_object()
        .cloned()
        .ok_or_else(|| anyhow!("expected JS object for config"))
}

/// Extracts the current JS `config_obj` from `state_rc` back into a `serde_json::Map`.
fn extract_js_config(
    state_rc: &Rc<RefCell<InspectorBuildState>>,
    boa: &mut boa_engine::Context,
) -> Result<Map<String, Value>> {
    let cfg_obj = state_rc.borrow().config_obj.clone();
    let json_val = JsValue::from(cfg_obj)
        .to_json(boa)
        .map_err(|e| anyhow!("config became non-JSON-serializable: {e}"))?;
    json_val
        .as_object()
        .cloned()
        .ok_or_else(|| anyhow!("config must remain a plain object"))
}
