//! Non-blocking `LocalSet` Boa JS runtime pool, CPU/IO dual-budget enforcement,
//! `rust_decimal` billing helpers, and SSRF-guarded Singleflight `linguist.http`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{Context, JsArgs, JsNativeError, JsResult, JsValue, Source, js_string};
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot};

use crate::config::ScriptEngineConfig;
use crate::models::{CompiledScriptUnit, ScriptSecretMap};
use crate::script_engine::compiler::HOOK_SPECS;
use crate::script_engine::inspector::InspectorExecutionResult;
use billing_host::active_slot_id;

mod admission;
mod billing_host;
mod http;
mod http_cache;
mod kv;
mod types;
mod vm;
mod worker;
use admission::{RuntimeAdmission, estimate_json_bytes};
use http::execute_http_fetch;
use http_cache::HttpCache;
use kv::ScriptKvStore;
pub(super) use types::DraftBuffer;
pub use types::{
    BillingExecutionOutput, BillingInput, BillingLineItem, BillingTimings, BillingTokens,
    CostItemKind, ScriptRuntimeStats, UsageOverride,
};
pub use vm::execution::inspector::{InspectorJobInput, InspectorOp};
use worker::{RuntimeJob, estimate_billing_job_bytes, spawn_worker_thread};

/// Atomic counters shared across `ScriptRuntimePool` workers and `HttpContext`.
#[derive(Debug, Default)]
pub(super) struct ScriptRuntimeCounters {
    /// Total lifecycle hook invocations, excluding `onBilling`.
    pub(super) lifecycle_calls: std::sync::atomic::AtomicU64,
    /// Total lifecycle hook failures/timeouts, excluding `onBilling`.
    pub(super) lifecycle_errors: std::sync::atomic::AtomicU64,
    /// Total `onBilling` chain invocations.
    pub(super) on_billing_calls: std::sync::atomic::AtomicU64,
    /// Total `onBilling` chain failures/timeouts.
    pub(super) on_billing_errors: std::sync::atomic::AtomicU64,
    /// Total `linguist.http` requests initiated.
    pub(super) http_calls: std::sync::atomic::AtomicU64,
    /// Total `linguist.http` TTL cache hits.
    pub(super) http_cache_hits: std::sync::atomic::AtomicU64,
    /// Total `linguist.http` singleflight coalesced waits.
    pub(super) http_singleflight_coalesced: std::sync::atomic::AtomicU64,
    /// Total `linguist.http` requests blocked by SSRF guard.
    pub(super) http_ssrf_blocked: std::sync::atomic::AtomicU64,
    /// Total `linguist.http` network/timeout errors.
    pub(super) http_errors: std::sync::atomic::AtomicU64,
}

/// Shared HTTP client and cache context injected into worker threads.
#[derive(Debug, Clone)]
struct HttpContext {
    /// Shared pooled `reqwest::Client`.
    client: reqwest::Client,
    /// Shared Singleflight + TTL cache.
    cache: Arc<HttpCache>,
    /// Bounded scoped cross-request KV store (`linguist.kv`).
    kv: Arc<ScriptKvStore>,
    /// Engine configuration (timeouts, SSRF rules).
    config: Arc<ScriptEngineConfig>,
    /// Shared execution and HTTP telemetry counters.
    counters: Arc<ScriptRuntimeCounters>,
    /// Optional shared invocation observer for billing units.
    script_logs: Arc<std::sync::OnceLock<crate::script_logs::ScriptLogSink>>,
}

/// Per-invocation mutable slot stored in thread-local map for native host callbacks.
struct HostInvocationSlot {
    /// Shared billing draft buffer (populated during `onBilling` runs).
    draft: Rc<RefCell<DraftBuffer>>,
    /// Frozen non-sensitive script configuration exposed as `linguist.config`.
    script_config: RefCell<Arc<Map<String, Value>>>,
    /// Decrypted script-scoped secrets exposed as `linguist.secrets`.
    script_secrets: RefCell<ScriptSecretMap>,
    /// HTTP helper context.
    http: HttpContext,
    /// Compiled script units allowed to share this invocation's HTTP cache namespace.
    cache_scope: Arc<[u64]>,
    /// Isolated KV namespace (owner entity ID or compile ID).
    kv_scope: String,
    /// Remaining HTTP call budget for this invocation.
    http_calls_used: Rc<AtomicUsize>,
    /// Max HTTP calls permitted in this invocation.
    max_http_calls: usize,
    /// Default HTTP timeout in milliseconds.
    default_net_timeout_ms: u64,
    /// Whether `linguist.http` is enabled in the current phase.
    allow_network: Cell<bool>,
    /// Whether `linguist.kv` write operations (`set`/`del`/`incr`) are enabled.
    allow_kv_write: Cell<bool>,
    /// Whether `linguist.secrets.get` is enabled in the current phase.
    allow_secrets: Cell<bool>,
}

thread_local! {
    /// Thread-local active invocation registry keyed by `slot_id`.
    static HOST_SLOTS: RefCell<HashMap<u64, HostInvocationSlot>> = RefCell::new(HashMap::new());
}

/// Pool of dedicated single-threaded `LocalSet` workers running `!Send` Boa VMs.
#[derive(Debug, Clone)]
pub struct ScriptRuntimePool {
    /// Round-robin bounded worker senders.
    workers: Arc<Vec<mpsc::Sender<RuntimeJob>>>,
    /// Round-robin index.
    rr: Arc<AtomicUsize>,
    /// Shared HTTP cache for stats inspection.
    http_cache: Arc<HttpCache>,
    /// Shared execution and HTTP telemetry counters.
    counters: Arc<ScriptRuntimeCounters>,
    /// Shared count-bounded admission retained through worker completion.
    admission: Arc<RuntimeAdmission>,
    /// Shared observer slot also held by workers.
    script_logs: Arc<std::sync::OnceLock<crate::script_logs::ScriptLogSink>>,
}

impl ScriptRuntimePool {
    /// Spawns a pool of `LocalSet` Boa worker threads.
    #[must_use]
    pub fn new(config: Arc<ScriptEngineConfig>) -> Self {
        let count = std::thread::available_parallelism()
            .map_or(2, std::num::NonZeroUsize::get)
            .clamp(2, 4);

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(2500))
            .pool_max_idle_per_host(16)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let http_cache = Arc::new(HttpCache::default());
        let kv = Arc::new(ScriptKvStore::default());
        let counters = Arc::new(ScriptRuntimeCounters::default());
        let admission = Arc::new(RuntimeAdmission::new());
        let script_logs = Arc::new(std::sync::OnceLock::new());
        let http_ctx = HttpContext {
            client,
            cache: Arc::clone(&http_cache),
            kv,
            config,
            counters: Arc::clone(&counters),
            script_logs: Arc::clone(&script_logs),
        };

        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            workers.push(spawn_worker_thread(idx, http_ctx.clone()));
        }

        Self {
            workers: Arc::new(workers),
            rr: Arc::new(AtomicUsize::new(0)),
            http_cache,
            counters,
            admission,
            script_logs,
        }
    }

    /// Attaches an observer to this pool and its workers once.
    pub fn set_script_logs(&self, sink: crate::script_logs::ScriptLogSink) {
        let _ = self.script_logs.set(sink);
    }

    /// Returns a snapshot of script execution and `linguist.http` counters.
    #[must_use]
    pub fn stats(&self) -> ScriptRuntimeStats {
        let entries = self.http_cache.entry_count();
        let admission = self.admission.stats();
        ScriptRuntimeStats {
            lifecycle_calls: self.counters.lifecycle_calls.load(Ordering::Relaxed),
            lifecycle_errors: self.counters.lifecycle_errors.load(Ordering::Relaxed),
            on_billing_calls: self.counters.on_billing_calls.load(Ordering::Relaxed),
            on_billing_errors: self.counters.on_billing_errors.load(Ordering::Relaxed),
            http_calls: self.counters.http_calls.load(Ordering::Relaxed),
            http_cache_hits: self.counters.http_cache_hits.load(Ordering::Relaxed),
            http_singleflight_coalesced: self
                .counters
                .http_singleflight_coalesced
                .load(Ordering::Relaxed),
            http_ssrf_blocked: self.counters.http_ssrf_blocked.load(Ordering::Relaxed),
            http_errors: self.counters.http_errors.load(Ordering::Relaxed),
            http_cache_entries: entries,
            admission_total_capacity: admission.total_capacity,
            admission_foreground_capacity: admission.foreground_capacity,
            admission_billing_capacity: admission.billing_capacity,
            admission_admitted: admission.admitted,
            admission_active_foreground: admission.active_foreground,
            admission_active_billing: admission.active_billing,
            admission_active_total: admission.active_total,
            admission_active_estimated_bytes: admission.active_estimated_bytes,
            admission_estimated_byte_capacity: admission.byte_capacity,
            admission_rejected: admission.rejected,
            admission_last_wait_us: admission.last_wait_us,
        }
    }

    /// Executes one v2 lifecycle hook using a JSON-only input.
    ///
    /// # Errors
    /// Returns an error if the hook is not exported, throws, or violates the registered contract.
    pub async fn execute_lifecycle_hook(
        &self,
        compile_id: u64,
        js_code: &str,
        hooks: &[String],
        hook: &str,
        context: &Value,
    ) -> Result<Option<Value>> {
        self.execute_lifecycle_hook_tracked(
            compile_id,
            js_code,
            hooks,
            hook,
            context,
            None,
            Arc::new(Map::new()),
            ScriptSecretMap::default(),
            None,
        )
        .await
    }

    /// Executes a lifecycle hook while reporting queued and worker-start stages.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_lifecycle_hook_tracked(
        &self,
        compile_id: u64,
        js_code: &str,
        hooks: &[String],
        hook: &str,
        context: &Value,
        kv_scope: Option<&str>,
        script_config: Arc<Map<String, Value>>,
        script_secrets: ScriptSecretMap,
        mut invocation: Option<&mut crate::script_logs::Invocation>,
    ) -> Result<Option<Value>> {
        let spec = HOOK_SPECS
            .iter()
            .find(|spec| spec.name == hook)
            .ok_or_else(|| anyhow!("unregistered lifecycle hook '{hook}'"))?;
        if !hooks.iter().any(|registered| registered == hook) {
            bail!("compiled script does not export lifecycle hook '{hook}'");
        }
        let estimated_bytes = estimate_json_bytes(context)
            .saturating_add(js_code.len().saturating_mul(2))
            .saturating_add(hook.len())
            .saturating_add(256);
        let admission_permit = self.admission.foreground(estimated_bytes).await?;
        if let Some(item) = &mut invocation {
            item.phase("waiting");
        }
        let marker = invocation.as_ref().map(|item| item.marker());
        let resolved_kv_scope = kv_scope
            .filter(|s| !s.is_empty())
            .map_or_else(|| compile_id.to_string(), str::to_string);
        let idx = self.rr.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let (tx, rx) = oneshot::channel();
        self.workers[idx]
            .send(RuntimeJob::Lifecycle {
                compile_id,
                js_code: js_code.to_string(),
                hook: hook.to_string(),
                kv_scope: resolved_kv_scope,
                script_config,
                script_secrets,
                marker,
                input: Box::new(context.clone()),
                reply: tx,
                admission_permit,
            })
            .await
            .map_err(|_| anyhow!("script worker pool channel closed"))?;
        self.counters
            .lifecycle_calls
            .fetch_add(1, Ordering::Relaxed);
        let result = rx
            .await
            .map_err(|_| anyhow!("script worker dropped lifecycle hook task"))?;
        if result.is_err() {
            self.counters
                .lifecycle_errors
                .fetch_add(1, Ordering::Relaxed);
        }
        if spec.has_decision {
            let output = result.as_ref().ok().and_then(Option::as_ref);
            let allowed: &[&str] = match hook {
                "onIngress" | "onMcpIngress" => &["continue", "reject", "respondLocal"],
                "onRoute" | "onMcpRoute" => &["continue", "skip", "selectRoute", "reject"],
                "onMcpListTools" => &["continue", "skip", "replaceTools", "reject"],
                "onPrepareAttempt" | "onMcpPrepareAttempt" => {
                    &["continue", "patchRequest", "reject"]
                }
                "onResponseHeaders" => &["continue", "configureResponse"],
                "onResponse" | "onMcpResponse" => &["continue", "replaceJson"],
                "onStreamEvent" => &["continue", "replaceDelta", "emitDeltas", "dropDelta"],
                "onMcpStreamEvent" => &["continue", "replaceDelta", "dropDelta"],
                "onUpstreamError" => &[
                    "continue",
                    "passThrough",
                    "nextCandidate",
                    "normalizeError",
                    "emptyCompletion",
                ],
                "onFinalize" | "onMcpFinalize" => &["continue", "audit"],
                "onHealthCheck" | "onMcpHealthCheck" => &["continue", "suspend", "resume"],
                "onMcpUpstreamError" => &[
                    "continue",
                    "passThrough",
                    "retryAttempt",
                    "nextCandidate",
                    "normalizeError",
                ],
                _ => &[],
            };
            if let Some(output) = output {
                let object = output
                    .as_object()
                    .ok_or_else(|| anyhow!("hook '{hook}' must return an action object"))?;
                let kind = object
                    .get("kind")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("hook '{hook}' action is missing required 'kind'"))?;
                if !allowed.contains(&kind) {
                    bail!("hook '{hook}' returned unknown action '{kind}'");
                }
            }
        }
        if hook == "onBilling" && result.as_ref().is_ok_and(Option::is_some) {
            bail!("hook 'onBilling' must return undefined");
        }
        result
    }

    /// Executes an ordered `onBilling` chain (`Provider` -> `Model`) asynchronously.
    ///
    /// # Errors
    /// Returns an error if the worker is unavailable, JS throws, or output amounts are invalid.
    pub async fn execute_billing_chain(
        &self,
        units: &[CompiledScriptUnit],
        input: &BillingInput,
    ) -> Result<BillingExecutionOutput> {
        let estimated_bytes = estimate_billing_job_bytes(units, input);
        let admission_permit = self.admission.billing(estimated_bytes).await?;
        let idx = self.rr.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let (tx, rx) = oneshot::channel();
        self.workers[idx]
            .send(RuntimeJob::Billing {
                units: units.to_vec(),
                input: Box::new(input.clone()),
                reply: tx,
                admission_permit,
            })
            .await
            .map_err(|_| anyhow!("script worker pool channel closed"))?;
        self.counters
            .on_billing_calls
            .fetch_add(1, Ordering::Relaxed);
        let res = rx
            .await
            .map_err(|_| anyhow!("script worker dropped billing task"))?;
        if res.is_err() {
            self.counters
                .on_billing_errors
                .fetch_add(1, Ordering::Relaxed);
        }
        res
    }

    /// Executes an interactive Inspector UI operation inside the isolated `editor` admission lane.
    ///
    /// # Errors
    /// Returns an error if the editor lane is saturated, JS throws, or limits are exceeded.
    pub async fn execute_inspector_op(
        &self,
        input: InspectorJobInput,
    ) -> Result<InspectorExecutionResult> {
        let estimated_bytes = estimate_json_bytes(&input.base_context)
            .saturating_add(input.js_code.len().saturating_mul(2))
            .saturating_add(64 * 1024);
        let admission_permit = self.admission.editor(estimated_bytes).await?;
        let idx = self.rr.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let (tx, rx) = oneshot::channel();
        self.workers[idx]
            .send(RuntimeJob::Inspector {
                input: Box::new(input),
                reply: tx,
                admission_permit,
            })
            .await
            .map_err(|_| anyhow!("script worker pool channel closed"))?;
        rx.await
            .map_err(|_| anyhow!("script worker dropped inspector task"))?
    }
}

/// Parsed options for `linguist.http.fetchJson` / `fetchText`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsHttpOptions {
    /// HTTP method (`GET`, `POST`, `PUT`, `DELETE`).
    #[serde(default)]
    method: Option<String>,
    /// Optional request headers.
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// Optional request body (string or JSON object).
    #[serde(default)]
    body: Option<Value>,
    /// Optional per-call timeout in milliseconds.
    #[serde(default)]
    timeout_ms: Option<u64>,
    /// Optional Singleflight + TTL cache key.
    #[serde(default)]
    cache_key: Option<String>,
    /// Optional TTL duration in seconds.
    #[serde(default)]
    cache_ttl_secs: Option<u64>,
}

/// Implements `linguist.http.fetchJson` and `linguist.http.fetchText` returning a `Promise`.
pub(super) fn js_http_fetch(
    args: &[JsValue],
    ctx: &mut Context,
    parse_json: bool,
) -> JsResult<JsValue> {
    let url = args
        .get_or_undefined(0)
        .to_string(ctx)?
        .to_std_string_escaped();
    let opts: JsHttpOptions = if args.get_or_undefined(1).is_null_or_undefined() {
        JsHttpOptions::default()
    } else {
        let json_val = args.get_or_undefined(1).to_json(ctx)?;
        serde_json::from_value(json_val).map_err(|err| {
            JsNativeError::typ().with_message(format!("invalid fetch options: {err}"))
        })?
    };

    let slot_id = active_slot_id(ctx)?;
    let (http, cache_scope, calls_used, max_calls, default_timeout_ms, allow_network) = HOST_SLOTS
        .with(|map| {
            let map_ref = map.borrow();
            let slot = map_ref
                .get(&slot_id)
                .ok_or_else(|| JsNativeError::typ().with_message("expired host slot"))?;
            Ok::<_, boa_engine::JsError>((
                slot.http.clone(),
                Arc::clone(&slot.cache_scope),
                slot.http_calls_used.clone(),
                slot.max_http_calls,
                slot.default_net_timeout_ms,
                slot.allow_network.get(),
            ))
        })?;

    if !allow_network {
        return Err(JsNativeError::typ()
            .with_message("linguist.http is disabled in this hook phase")
            .into());
    }

    let used = calls_used.fetch_add(1, Ordering::Relaxed);
    if used >= max_calls {
        return Err(JsNativeError::range()
            .with_message(format!(
                "linguist.http call limit ({max_calls}) exceeded for this stage"
            ))
            .into());
    }

    let promise = JsPromise::from_future(
        async move {
            let result = execute_http_fetch(http, cache_scope, url, opts, default_timeout_ms).await;
            match result {
                Ok(raw_json) => Ok(if parse_json {
                    let parsed: Value = serde_json::from_str(&raw_json).map_err(|e| {
                        JsNativeError::typ().with_message(format!("invalid JSON payload: {e}"))
                    })?;
                    let body_str = parsed
                        .get("body")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let body_val: Value = serde_json::from_str(body_str).map_err(|e| {
                        JsNativeError::typ()
                            .with_message(format!("response is not valid JSON: {e}"))
                    })?;
                    // Convert via `serde_json::Value` inside a synchronous context step.
                    let encoded = serde_json::to_string(&body_val).unwrap_or_default();
                    JsValue::new(js_string!(encoded))
                } else {
                    JsValue::new(js_string!(raw_json.as_ref()))
                }),
                Err(err) => Err(JsNativeError::typ()
                    .with_message(format!("linguist.http error: {err}"))
                    .into()),
            }
        },
        ctx,
    );

    // Parse the JSON string inside `.then(JSON.parse)` on JS side so `JsValue::from_json` runs cleanly.
    let parse_code = if parse_json {
        "(p) => p.then((s) => JSON.parse(s))"
    } else {
        "(p) => p"
    };
    let helper_fn = boa_engine::Script::parse(Source::from_bytes(parse_code.as_bytes()), None, ctx)
        .map_err(|e| JsNativeError::typ().with_message(e.to_string()))?
        .evaluate(ctx)?;
    if let Some(callable) = helper_fn.as_callable() {
        return callable.call(&JsValue::undefined(), &[promise.into()], ctx);
    }
    Ok(promise.into())
}
