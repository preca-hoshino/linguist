//! Isolated Boa JS/TS sandbox pool for MCP `search` and `execute` tools.
//!
//! Completely separate from the gateway hot-path `ScriptRuntimePool`:
//! - Uses a fresh Boa `Context` per invocation (no cross-call state leakage).
//! - Never registers `linguist.http` or any outbound network capability.
//! - Bridges `linguist.request()` onto the main Tokio runtime handle.

pub(super) mod receipts;

use self::receipts::Receipts;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use boa_engine::builtins::promise::PromiseState;
use boa_engine::job::{FutureJob, JobQueue, NativeJob};
use boa_engine::object::ObjectInitializer;
use boa_engine::object::builtins::JsPromise;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsArgs, JsNativeError, JsResult, JsValue, NativeFunction, Source, js_string,
};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::config::McpConfig;
use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::dispatcher::{McpApiRequest, dispatch_api_request};
use crate::script_engine::compiler::{host_hooks_for_mb, strip_typescript_annotations};
use crate::state::AppState;

/// Maximum console log entries retained per sandbox invocation.
const MAX_CONSOLE_ENTRIES: usize = 100;

/// Maximum total bytes across all console log entries per invocation.
const MAX_CONSOLE_BYTES: usize = 8 * 1024;

/// Result of a completed sandbox execution.
#[derive(Debug, Clone)]
pub struct SandboxOutput {
    /// JSON-serialized return value (`Value::Null` for `undefined`).
    pub value: Value,
    /// Captured `console.{log,warn,error}` lines.
    pub logs: Vec<String>,
    /// Number of console lines dropped after exceeding buffer caps.
    pub truncated_logs: usize,
    /// Number of `linguist.request()` calls performed.
    pub api_calls: usize,
}

/// Kind of MCP sandbox execution.
enum SandboxTaskKind {
    /// Policy-filtered `OpenAPI` spec query (`spec` injected, no `linguist.request`).
    Search {
        /// Active MCP token policy used to filter advertised routes.
        policy: McpAccessPolicy,
    },
    /// API orchestration (`linguist.request` injected, no `spec`).
    Execute {
        /// Access policy enforced by the dispatcher.
        policy: McpAccessPolicy,
    },
}

/// Job dispatched to a dedicated `LocalSet` Boa worker thread.
struct SandboxJob {
    /// Execution mode (`Search` or `Execute`).
    kind: SandboxTaskKind,
    /// Raw JS/TS source code.
    code: String,
    /// Shared request outcomes for the enclosing invocation.
    receipts: Arc<Receipts>,
    /// Reply channel for sandbox output.
    reply: oneshot::Sender<Result<SandboxOutput>>,
    /// Keeps shared concurrency capacity until this job exits or is discarded.
    _permit: tokio::sync::OwnedSemaphorePermit,
}

/// Dedicated Boa sandbox pool for MCP `search` and `execute`.
#[derive(Debug)]
pub struct McpSandboxPool {
    /// Active MCP sandbox configuration.
    config: Arc<McpConfig>,
    /// Worker thread job senders.
    workers: Vec<mpsc::Sender<SandboxJob>>,
    /// Round-robin worker index.
    rr: AtomicUsize,
    /// Global concurrency semaphore shared with typed operations.
    semaphore: Arc<Semaphore>,
}

impl McpSandboxPool {
    /// Starts `config.workers` dedicated OS threads running single-threaded Tokio `LocalSet`s.
    #[must_use]
    pub fn new(
        config: Arc<McpConfig>,
        state: &AppState,
        main_handle: &tokio::runtime::Handle,
        semaphore: Arc<Semaphore>,
    ) -> Self {
        let worker_count = config.workers.max(1);
        let max_concurrency = config.max_concurrency.max(1);
        let mut workers = Vec::with_capacity(worker_count);

        for idx in 0..worker_count {
            let (tx, mut rx) =
                mpsc::channel::<SandboxJob>(max_concurrency.saturating_mul(4).max(16));
            let worker_cfg = Arc::clone(&config);
            let worker_state = state.clone();
            let worker_handle = main_handle.clone();

            let spawn_res = std::thread::Builder::new()
                .name(format!("linguist-mcp-boa-{idx}"))
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    let Ok(rt) = rt else {
                        tracing::error!(worker = idx, "failed to create MCP Boa Tokio runtime");
                        return;
                    };
                    let local = tokio::task::LocalSet::new();
                    local.block_on(&rt, async move {
                        while let Some(job) = rx.recv().await {
                            if job.reply.is_closed() {
                                continue;
                            }
                            let SandboxJob {
                                kind,
                                code,
                                reply,
                                receipts,
                                _permit: permit,
                            } = job;
                            let res = execute_sandbox_job(
                                &worker_cfg,
                                &worker_state,
                                &worker_handle,
                                kind,
                                &code,
                                receipts,
                            )
                            .await;
                            let _ = reply.send(res);
                            drop(permit);
                        }
                    });
                });

            if let Err(err) = spawn_res {
                tracing::error!(worker = idx, error = %err, "failed to spawn MCP Boa worker thread");
            }
            workers.push(tx);
        }

        Self {
            config,
            workers,
            rr: AtomicUsize::new(0),
            semaphore,
        }
    }

    /// Runs a read-only `search` snippet against the pre-resolved `OpenAPI` `spec`.
    ///
    /// # Errors
    /// Returns an error if concurrency limit, code size, syntax, or CPU/wall limits are exceeded.
    pub async fn run_search(&self, code: String, policy: McpAccessPolicy) -> Result<SandboxOutput> {
        self.dispatch(SandboxTaskKind::Search { policy }, code, Arc::default())
            .await
    }

    /// Runs an `execute` snippet with `linguist.request()` bound to `policy`.
    ///
    /// # Errors
    /// Returns an error if concurrency limit, code size, syntax, API limit, or CPU/wall limits fail.
    pub(super) async fn run_execute(
        &self,
        code: String,
        policy: McpAccessPolicy,
        receipts: Arc<Receipts>,
    ) -> Result<SandboxOutput> {
        self.dispatch(SandboxTaskKind::Execute { policy }, code, receipts)
            .await
    }

    /// Enforces code size, concurrency semaphore, and wall-clock timeout around worker dispatch.
    async fn dispatch(
        &self,
        kind: SandboxTaskKind,
        code: String,
        receipts: Arc<Receipts>,
    ) -> Result<SandboxOutput> {
        let started = std::time::Instant::now();
        let wall_limit = Duration::from_millis(self.config.wall_timeout_ms.max(100));
        if code.len() > self.config.max_code_bytes {
            bail!(
                "code exceeds maximum allowed size ({} > {} bytes)",
                code.len(),
                self.config.max_code_bytes
            );
        }
        if code.trim().is_empty() {
            bail!("code must not be empty");
        }

        let acquire_budget =
            Duration::from_millis(500).min(wall_limit.saturating_sub(started.elapsed()));
        let permit =
            tokio::time::timeout(acquire_budget, Arc::clone(&self.semaphore).acquire_owned())
                .await
                .map_err(|_| {
                    if started.elapsed() >= wall_limit {
                        anyhow!(
                            "MCP execution exceeded {}ms wall-clock timeout",
                            wall_limit.as_millis()
                        )
                    } else {
                        anyhow!("MCP sandbox is busy (concurrency limit reached)")
                    }
                })?
                .map_err(|_| anyhow!("MCP sandbox semaphore closed"))?;

        let idx = self.rr.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let (tx, rx) = oneshot::channel();
        tokio::time::timeout(wall_limit.saturating_sub(started.elapsed()), async {
            self.workers[idx]
                .send(SandboxJob {
                    kind,
                    code,
                    reply: tx,
                    receipts,
                    _permit: permit,
                })
                .await
                .map_err(|_| anyhow!("MCP sandbox worker channel closed"))?;
            rx.await
                .map_err(|_| anyhow!("MCP sandbox worker dropped task"))?
        })
        .await
        .map_err(|_| {
            anyhow!(
                "MCP execution exceeded {}ms wall-clock timeout",
                wall_limit.as_millis()
            )
        })?
    }
}

/// Bounded buffer capturing `console.log`, `console.warn`, and `console.error`.
#[derive(Default)]
struct ConsoleBuffer {
    /// Captured formatted lines.
    lines: Vec<String>,
    /// Cumulative byte count across captured lines.
    total_bytes: usize,
    /// Number of dropped lines after hitting buffer limits.
    truncated: usize,
}

impl ConsoleBuffer {
    /// Appends one formatted log line if within entry and byte limits.
    fn push(&mut self, level: Option<&str>, msg: String) {
        if self.lines.len() >= MAX_CONSOLE_ENTRIES || self.total_bytes >= MAX_CONSOLE_BYTES {
            self.truncated = self.truncated.saturating_add(1);
            return;
        }
        let formatted = match level {
            Some(lvl) => format!("[{lvl}] {msg}"),
            None => msg,
        };
        self.total_bytes = self.total_bytes.saturating_add(formatted.len());
        self.lines.push(formatted);
    }
}

/// Non-blocking Boa `JobQueue` tracking pure JS CPU execution time independently of awaited IO.
struct McpJobQueue {
    /// Pending microtask jobs.
    jobs: RefCell<VecDeque<NativeJob>>,
    /// Count of inflight `FutureJob`s.
    pending_futures: Cell<usize>,
    /// Sender for completed `FutureJob`s.
    tx: mpsc::UnboundedSender<NativeJob>,
    /// Receiver for completed `FutureJob`s.
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<NativeJob>>,
    /// Accumulated pure JS CPU duration.
    cpu_elapsed: Cell<Duration>,
    /// Configured JS CPU budget.
    cpu_limit: Cell<Duration>,
    /// Flag set when JS CPU execution exceeds `cpu_limit`.
    cpu_timed_out: Cell<bool>,
}

impl McpJobQueue {
    /// Creates a new `McpJobQueue` with the given CPU budget.
    fn new(cpu_limit: Duration) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            jobs: RefCell::new(VecDeque::new()),
            pending_futures: Cell::new(0),
            tx,
            rx: tokio::sync::Mutex::new(rx),
            cpu_elapsed: Cell::new(Duration::ZERO),
            cpu_limit: Cell::new(cpu_limit),
            cpu_timed_out: Cell::new(false),
        }
    }

    /// Accumulates synchronous JS CPU duration and returns `true` if budget was exceeded.
    fn record_cpu(&self, delta: Duration) -> bool {
        let total = self.cpu_elapsed.get().saturating_add(delta);
        self.cpu_elapsed.set(total);
        if total > self.cpu_limit.get() {
            self.cpu_timed_out.set(true);
            true
        } else {
            false
        }
    }
}

impl JobQueue for McpJobQueue {
    fn enqueue_promise_job(&self, job: NativeJob, _: &mut Context) {
        self.jobs.borrow_mut().push_back(job);
    }

    fn run_jobs(&self, context: &mut Context) {
        loop {
            let next = self.jobs.borrow_mut().pop_front();
            let Some(job) = next else {
                break;
            };
            let t0 = Instant::now();
            let res = job.call(context);
            if self.record_cpu(t0.elapsed()) || res.is_err() {
                self.jobs.borrow_mut().clear();
                return;
            }
        }
    }

    fn enqueue_future_job(&self, future: FutureJob, _: &mut Context) {
        self.pending_futures
            .set(self.pending_futures.get().saturating_add(1));
        let tx = self.tx.clone();
        tokio::task::spawn_local(async move {
            let job = future.await;
            let _ = tx.send(job);
        });
    }

    fn run_jobs_async<'a, 'ctx, 'fut>(
        &'a self,
        context: &'ctx mut Context,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'fut>>
    where
        'a: 'fut,
        'ctx: 'fut,
    {
        Box::pin(async move {
            loop {
                self.run_jobs(context);
                if self.cpu_timed_out.get() || self.pending_futures.get() == 0 {
                    break;
                }
                let next_job = {
                    let mut rx = self.rx.lock().await;
                    rx.recv().await
                };
                let Some(job) = next_job else {
                    break;
                };
                self.pending_futures
                    .set(self.pending_futures.get().saturating_sub(1));
                self.jobs.borrow_mut().push_back(job);
            }
        })
    }
}

/// Per-invocation host slot stored in thread-local `MCP_SLOTS`.
struct McpHostSlot {
    /// Bounded console output buffer.
    console: Rc<RefCell<ConsoleBuffer>>,
    /// Shared gateway `AppState` for in-process dispatch.
    state: AppState,
    /// Main Tokio runtime handle for spawning async API calls.
    main_handle: tokio::runtime::Handle,
    /// Per-request access policy.
    policy: McpAccessPolicy,
    /// Maximum `linguist.request()` calls allowed in this invocation.
    max_api_calls: usize,
    /// Number of `linguist.request()` calls made so far.
    api_calls_used: Rc<Cell<usize>>,
    /// Shared request outcomes for the enclosing invocation.
    receipts: Arc<Receipts>,
}

/// Monotonic slot ID generator for MCP Boa invocations.
static NEXT_MCP_SLOT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Active MCP sandbox invocation slots keyed by `slot_id`.
    static MCP_SLOTS: RefCell<HashMap<u64, McpHostSlot>> = RefCell::new(HashMap::new());
}

/// RAII guard removing an entry from `MCP_SLOTS` on drop.
struct McpSlotGuard(u64);

impl Drop for McpSlotGuard {
    fn drop(&mut self) {
        MCP_SLOTS.with(|map| {
            map.borrow_mut().remove(&self.0);
        });
    }
}

/// Executes a single `search` or `execute` snippet in a fresh, isolated Boa VM.
#[allow(clippy::too_many_lines)]
async fn execute_sandbox_job(
    config: &McpConfig,
    state: &AppState,
    main_handle: &tokio::runtime::Handle,
    kind: SandboxTaskKind,
    raw_code: &str,
    receipts: Arc<Receipts>,
) -> Result<SandboxOutput> {
    let cpu_limit = Duration::from_millis(config.cpu_timeout_ms.max(10));
    let job_queue = Rc::new(McpJobQueue::new(cpu_limit));
    let mut boa = boa_engine::context::ContextBuilder::new()
        .host_hooks(host_hooks_for_mb(config.memory_limit_mb.max(8)))
        .job_queue(Rc::clone(&job_queue))
        .build()
        .map_err(|err| anyhow!("failed to initialize MCP Boa VM: {err}"))?;

    let limits = boa.runtime_limits_mut();
    limits.set_loop_iteration_limit(config.loop_iteration_limit.max(1000));
    limits.set_recursion_limit(256);
    limits.set_stack_size_limit(8_192);

    let console_buf = Rc::new(RefCell::new(ConsoleBuffer::default()));
    let api_calls_used = Rc::new(Cell::new(0usize));
    let policy = match kind {
        SandboxTaskKind::Search { policy } | SandboxTaskKind::Execute { policy } => policy,
    };

    let slot_id = NEXT_MCP_SLOT_ID.fetch_add(1, Ordering::Relaxed);
    let _slot_guard = McpSlotGuard(slot_id);
    MCP_SLOTS.with(|map| {
        map.borrow_mut().insert(
            slot_id,
            McpHostSlot {
                console: Rc::clone(&console_buf),
                state: state.clone(),
                main_handle: main_handle.clone(),
                policy,
                max_api_calls: config.max_api_calls.max(1),
                api_calls_used: Rc::clone(&api_calls_used),
                receipts,
            },
        );
    });
    boa.insert_data(slot_id);

    register_console(&mut boa)?;

    match kind {
        SandboxTaskKind::Search { policy } => {
            let filtered_spec = crate::mcp::spec::openapi_spec_for_policy(policy);
            let spec_val = JsValue::from_json(&filtered_spec, &mut boa)
                .map_err(|err| anyhow!("failed to inject OpenAPI spec into VM: {err}"))?;
            boa.global_object()
                .define_property_or_throw(
                    js_string!("spec"),
                    boa_engine::property::PropertyDescriptor::builder()
                        .value(spec_val)
                        .writable(false)
                        .enumerable(true)
                        .configurable(false)
                        .build(),
                    &mut boa,
                )
                .map_err(|err| anyhow!("failed to register global spec: {err}"))?;
        }
        SandboxTaskKind::Execute { .. } => {
            register_linguist_request(&mut boa)?;
        }
    }

    // Preserve valid JavaScript, including nested script source in write payloads.
    let script = parse_wrapped_script(raw_code, &mut boa).or_else(|original| {
        let stripped = strip_typescript_annotations(raw_code);
        if stripped == raw_code {
            Err(original)
        } else {
            parse_wrapped_script(&stripped, &mut boa)
        }
    })?;

    let t0 = Instant::now();
    let eval_val = script
        .evaluate(&mut boa)
        .map_err(|err| anyhow!("JS evaluation error: {err}"))?;
    if job_queue.record_cpu(t0.elapsed()) {
        bail!("MCP script exceeded {}ms CPU budget", cpu_limit.as_millis());
    }

    let resolved = if eval_val
        .as_object()
        .is_some_and(|obj| JsPromise::from_object(obj.clone()).is_ok())
    {
        boa.run_jobs_async().await;
        if job_queue.cpu_timed_out.get() {
            bail!("MCP script exceeded {}ms CPU budget", cpu_limit.as_millis());
        }
        let obj = eval_val
            .as_object()
            .ok_or_else(|| anyhow!("expected Promise object"))?;
        let promise = JsPromise::from_object(obj.clone())
            .map_err(|err| anyhow!("invalid Promise state: {err}"))?;
        match promise.state() {
            PromiseState::Fulfilled(val) => val,
            PromiseState::Rejected(err_val) => {
                let msg = err_val.to_string(&mut boa).map_or_else(
                    |_| "unknown JS promise rejection".to_string(),
                    |s| s.to_std_string_escaped(),
                );
                bail!("{msg}");
            }
            PromiseState::Pending => bail!("MCP script Promise did not settle"),
        }
    } else {
        eval_val
    };

    let value = js_value_to_serde_json(&resolved, &mut boa)
        .map_err(|err| anyhow!("return value is not JSON-serializable: {err}"))?;

    let buf = console_buf.borrow();
    Ok(SandboxOutput {
        value,
        logs: buf.lines.clone(),
        truncated_logs: buf.truncated,
        api_calls: api_calls_used.get(),
    })
}

/// Parses user code first as an expression (e.g. `async () => { ... }`), falling back to
/// a statement body inside an async IIFE.
fn parse_wrapped_script(stripped: &str, boa: &mut Context) -> Result<boa_engine::Script> {
    let trimmed = stripped.trim().trim_end_matches(';');
    let expr_src = format!(
        "(async () => {{\nconst __target = ({trimmed});\nreturn typeof __target === \"function\" ? await __target() : __target;\n}})()"
    );
    if let Ok(script) =
        boa_engine::Script::parse(Source::from_bytes(expr_src.as_bytes()), None, boa)
    {
        return Ok(script);
    }

    let stmt_src = format!("(async () => {{\n{stripped}\n}})()");
    boa_engine::Script::parse(Source::from_bytes(stmt_src.as_bytes()), None, boa)
        .map_err(|err| anyhow!("JS syntax error: {err}"))
}

/// Registers a bounded `console.{log,warn,error}` global on the Boa context.
fn register_console(boa: &mut Context) -> Result<()> {
    let console_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                Ok(js_console_write(None, args, ctx))
            }),
            js_string!("log"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                Ok(js_console_write(Some("warn"), args, ctx))
            }),
            js_string!("warn"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| {
                Ok(js_console_write(Some("error"), args, ctx))
            }),
            js_string!("error"),
            1,
        )
        .build();

    boa.register_global_property(js_string!("console"), console_obj, Attribute::READONLY)
        .map_err(|err| anyhow!("failed to register console: {err}"))?;
    Ok(())
}

/// Appends formatted JS arguments into the active invocation's [`ConsoleBuffer`].
fn js_console_write(level: Option<&str>, args: &[JsValue], ctx: &mut Context) -> JsValue {
    let mut parts = Vec::with_capacity(args.len());
    for arg in args {
        let s = if arg.is_object() {
            js_value_to_serde_json(arg, ctx).map_or_else(
                |_| {
                    arg.to_string(ctx)
                        .map_or_else(|_| "[object]".to_string(), |j| j.to_std_string_escaped())
                },
                |val| serde_json::to_string(&val).unwrap_or_else(|_| "[object]".to_string()),
            )
        } else {
            arg.to_string(ctx)
                .map_or_else(|_| String::new(), |j| j.to_std_string_escaped())
        };
        parts.push(s);
    }

    if let Some(&slot_id) = ctx.get_data::<u64>() {
        MCP_SLOTS.with(|map| {
            if let Some(slot) = map.borrow().get(&slot_id) {
                slot.console.borrow_mut().push(level, parts.join(" "));
            }
        });
    }
    JsValue::undefined()
}

/// Registers the global `linguist.request(options)` helper on the Boa context.
fn register_linguist_request(boa: &mut Context) -> Result<()> {
    let linguist_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_linguist_request(args, ctx)),
            js_string!("request"),
            1,
        )
        .build();

    boa.register_global_property(js_string!("linguist"), linguist_obj, Attribute::READONLY)
        .map_err(|err| anyhow!("failed to register linguist global: {err}"))?;
    Ok(())
}

/// Native implementation of `await linguist.request({ method, path, query, body, throwOnError })`.
fn js_linguist_request(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let opt_val = args.get_or_undefined(0);
    let raw_json = js_value_to_serde_json(opt_val, ctx).map_err(|err| {
        JsNativeError::typ().with_message(format!("linguist.request options must be JSON: {err}"))
    })?;
    let throw_on_error = raw_json
        .get("throwOnError")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let req: McpApiRequest = serde_json::from_value(raw_json).map_err(|err| {
        JsNativeError::typ().with_message(format!("invalid linguist.request options: {err}"))
    })?;

    let slot_id = ctx
        .get_data::<u64>()
        .copied()
        .ok_or_else(|| JsNativeError::typ().with_message("missing MCP host slot"))?;

    let (state, main_handle, policy, receipts, index, write) = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let Some(slot) = borrow.get(&slot_id) else {
            return Err(JsNativeError::typ().with_message("inactive MCP host slot"));
        };
        let used = slot.api_calls_used.get();
        if used >= slot.max_api_calls {
            return Err(JsNativeError::typ().with_message(format!(
                "api_call_limit_exceeded: maximum {} linguist.request() calls per execution",
                slot.max_api_calls
            )));
        }
        let (index, write) = slot
            .receipts
            .start(&req)
            .ok_or_else(|| JsNativeError::typ().with_message("MCP invocation already ended"))?;
        slot.api_calls_used.set(used + 1);
        Ok((
            slot.state.clone(),
            slot.main_handle.clone(),
            slot.policy,
            Arc::clone(&slot.receipts),
            index,
            write,
        ))
    })?;

    let promise = JsPromise::from_future(
        async move {
            let resp = main_handle
                .spawn(async move { dispatch_api_request(&state, policy, req).await })
                .await
                .map_err(|err| {
                    JsNativeError::typ().with_message(format!("internal task join error: {err}"))
                })?;

            receipts.finish(index, write, &resp);
            if resp.is_ok() {
                let encoded = serde_json::to_string(&resp.body).map_err(|err| {
                    JsNativeError::typ().with_message(format!("JSON encode error: {err}"))
                })?;
                Ok(JsValue::new(js_string!(encoded)))
            } else if !throw_on_error {
                let envelope = json!({
                    "ok": false,
                    "status": resp.status,
                    "error": resp.body,
                });
                let encoded = serde_json::to_string(&envelope).map_err(|err| {
                    JsNativeError::typ().with_message(format!("JSON encode error: {err}"))
                })?;
                Ok(JsValue::new(js_string!(encoded)))
            } else {
                Err(JsNativeError::typ()
                    .with_message(format!("HTTP {}: {}", resp.status, resp.body))
                    .into())
            }
        },
        ctx,
    );

    let parse_code = "(p) => p.then((s) => JSON.parse(s))";
    let helper_fn = boa_engine::Script::parse(Source::from_bytes(parse_code.as_bytes()), None, ctx)
        .map_err(|err| JsNativeError::typ().with_message(format!("promise wrapper error: {err}")))?
        .evaluate(ctx)?;
    let callable = helper_fn
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("promise wrapper is not callable"))?;
    callable.call(&JsValue::undefined(), &[promise.into()], ctx)
}

/// Safely converts a [`JsValue`] to [`serde_json::Value`] via ECMAScript `JSON.stringify`.
///
/// Unlike `boa_engine`'s `JsValue::to_json()`, which panics with `not yet implemented` when
/// an object contains `undefined` properties, `JSON.stringify` omits `undefined` object
/// properties, converts `undefined` array elements to `null`, and returns JS errors cleanly.
fn js_value_to_serde_json(val: &JsValue, ctx: &mut Context) -> Result<Value> {
    if val.is_null_or_undefined() {
        return Ok(Value::Null);
    }

    let json_global = ctx
        .global_object()
        .get(js_string!("JSON"), ctx)
        .map_err(|err| anyhow!("missing JSON global: {err}"))?;
    let json_obj = json_global
        .as_object()
        .ok_or_else(|| anyhow!("JSON global is not an object"))?;
    let stringify_fn = json_obj
        .get(js_string!("stringify"), ctx)
        .map_err(|err| anyhow!("missing JSON.stringify: {err}"))?;
    let stringify_callable = stringify_fn
        .as_callable()
        .ok_or_else(|| anyhow!("JSON.stringify is not callable"))?;

    let encoded = stringify_callable
        .call(&json_global, std::slice::from_ref(val), ctx)
        .map_err(|err| anyhow!("{err}"))?;

    if encoded.is_null_or_undefined() {
        return Ok(Value::Null);
    }

    let s = encoded
        .as_string()
        .ok_or_else(|| anyhow!("JSON.stringify did not return a string"))?
        .to_std_string_escaped();
    serde_json::from_str(&s).map_err(|err| anyhow!("JSON parse error: {err}"))
}
