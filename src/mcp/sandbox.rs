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
use crate::mcp::operations::discover::{
    describe_operation, discover_operations, parse_search_limit,
};
use crate::mcp::operations::execute::{execute_operation, run_recipe};
use crate::mcp::spec::openapi_spec_for_policy;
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

/// Category of a sandbox execution failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxFailureKind {
    /// JavaScript syntax or TypeScript stripping failed.
    Syntax,
    /// JavaScript evaluation or promise rejection failed.
    Runtime,
    /// The pure JS CPU budget was exceeded.
    CpuLimit,
    /// The wall-clock budget was exceeded.
    WallTimeout,
    /// The VM memory limit was exceeded.
    Memory,
    /// The per-invocation API call limit was exceeded.
    ApiCallLimit,
    /// Shared sandbox concurrency was saturated.
    Busy,
    /// An operation was rejected by the read-only policy.
    ReadOnly,
    /// A transport or upstream availability failure occurred.
    Transport,
    /// A helper was called with invalid arguments.
    InvalidRequest,
    /// Any other sandbox setup or runtime failure.
    Other,
}

/// Structured sandbox failure with captured console output.
#[derive(Debug, Clone)]
pub struct SandboxFailure {
    /// Failure category used to pick a stable public error code.
    pub kind: SandboxFailureKind,
    /// Sanitized diagnostic message.
    pub message: String,
    /// Console lines captured before the failure.
    pub logs: Vec<String>,
    /// Number of console lines dropped after buffer caps.
    pub truncated_logs: usize,
}

impl SandboxFailure {
    /// Creates a failure without console output.
    fn new(kind: SandboxFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            logs: Vec::new(),
            truncated_logs: 0,
        }
    }

    /// Creates a failure from an internal anyhow error and captured console output.
    fn from_anyhow(error: &anyhow::Error, logs: Vec<String>, truncated_logs: usize) -> Self {
        let message = error.to_string();
        Self {
            kind: classify_failure_kind(&message),
            message,
            logs,
            truncated_logs,
        }
    }
}

impl From<anyhow::Error> for SandboxFailure {
    fn from(error: anyhow::Error) -> Self {
        let message = error.to_string();
        Self {
            kind: classify_failure_kind(&message),
            message,
            logs: Vec::new(),
            truncated_logs: 0,
        }
    }
}

/// Classifies an internal sandbox error message into a public failure category.
fn classify_failure_kind(message: &str) -> SandboxFailureKind {
    if message.contains("JS syntax error") || message.contains("SyntaxError") {
        SandboxFailureKind::Syntax
    } else if message.contains("CPU budget") {
        SandboxFailureKind::CpuLimit
    } else if message.contains("wall-clock timeout") || message.contains("MCP execution exceeded") {
        SandboxFailureKind::WallTimeout
    } else if message.to_ascii_lowercase().contains("out of memory")
        || message.contains("memory limit")
    {
        SandboxFailureKind::Memory
    } else if message.contains("api_call_limit_exceeded") {
        SandboxFailureKind::ApiCallLimit
    } else if message.contains("busy (concurrency limit reached)") {
        SandboxFailureKind::Busy
    } else if message.contains("mcp_read_only") {
        SandboxFailureKind::ReadOnly
    } else if message.contains("ECONNRESET")
        || message.contains("socket connection")
        || message.contains("HTTP 502")
        || message.contains("HTTP 503")
        || message.contains("HTTP 504")
        || message.contains("HTTP 525")
    {
        SandboxFailureKind::Transport
    } else if message.contains("options must be JSON")
        || message.contains("invalid linguist.request options")
        || message.contains("missing field")
        || message.contains("invalid argument")
    {
        SandboxFailureKind::InvalidRequest
    } else {
        SandboxFailureKind::Runtime
    }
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
    reply: oneshot::Sender<std::result::Result<SandboxOutput, SandboxFailure>>,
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
    pub async fn run_search(
        &self,
        code: String,
        policy: McpAccessPolicy,
    ) -> std::result::Result<SandboxOutput, SandboxFailure> {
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
    ) -> std::result::Result<SandboxOutput, SandboxFailure> {
        self.dispatch(SandboxTaskKind::Execute { policy }, code, receipts)
            .await
    }

    /// Enforces code size, concurrency semaphore, and wall-clock timeout around worker dispatch.
    async fn dispatch(
        &self,
        kind: SandboxTaskKind,
        code: String,
        receipts: Arc<Receipts>,
    ) -> std::result::Result<SandboxOutput, SandboxFailure> {
        let started = std::time::Instant::now();
        let wall_limit = Duration::from_millis(self.config.wall_timeout_ms.max(100));
        if code.len() > self.config.max_code_bytes {
            return Err(SandboxFailure::new(
                SandboxFailureKind::InvalidRequest,
                format!(
                    "code exceeds maximum allowed size ({} > {} bytes)",
                    code.len(),
                    self.config.max_code_bytes
                ),
            ));
        }
        if code.trim().is_empty() {
            return Err(SandboxFailure::new(
                SandboxFailureKind::InvalidRequest,
                "code must not be empty",
            ));
        }

        let acquire_budget =
            Duration::from_millis(500).min(wall_limit.saturating_sub(started.elapsed()));
        let permit =
            tokio::time::timeout(acquire_budget, Arc::clone(&self.semaphore).acquire_owned())
                .await
                .map_err(|_| {
                    if started.elapsed() >= wall_limit {
                        SandboxFailure::new(
                            SandboxFailureKind::WallTimeout,
                            format!(
                                "MCP execution exceeded {}ms wall-clock timeout",
                                wall_limit.as_millis()
                            ),
                        )
                    } else {
                        SandboxFailure::new(
                            SandboxFailureKind::Busy,
                            "MCP sandbox is busy (concurrency limit reached)",
                        )
                    }
                })?
                .map_err(|_| {
                    SandboxFailure::new(SandboxFailureKind::Busy, "MCP sandbox semaphore closed")
                })?;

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
                .map_err(|_| {
                    SandboxFailure::new(
                        SandboxFailureKind::Other,
                        "MCP sandbox worker channel closed",
                    )
                })?;
            rx.await.map_err(|_| {
                SandboxFailure::new(SandboxFailureKind::Other, "MCP sandbox worker dropped task")
            })?
        })
        .await
        .map_err(|_| {
            SandboxFailure::new(
                SandboxFailureKind::WallTimeout,
                format!(
                    "MCP execution exceeded {}ms wall-clock timeout",
                    wall_limit.as_millis()
                ),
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
    /// Lazy policy-filtered `OpenAPI` spec cache for `codemode.spec()`.
    spec_cache: Rc<RefCell<Option<Value>>>,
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
) -> std::result::Result<SandboxOutput, SandboxFailure> {
    let console_buf = Rc::new(RefCell::new(ConsoleBuffer::default()));
    let api_calls_used = Rc::new(Cell::new(0usize));
    let policy = match kind {
        SandboxTaskKind::Search { policy } | SandboxTaskKind::Execute { policy } => policy,
    };
    let is_search = matches!(kind, SandboxTaskKind::Search { .. });
    let spec_cache = Rc::new(RefCell::new(None));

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
                spec_cache,
            },
        );
    });

    let outcome = run_sandbox_body(config, slot_id, is_search, raw_code).await;
    let (logs, truncated_logs) = {
        let buf = console_buf.borrow();
        (buf.lines.clone(), buf.truncated)
    };
    match outcome {
        Ok(mut output) => {
            output.logs = logs;
            output.truncated_logs = truncated_logs;
            output.api_calls = api_calls_used.get();
            Ok(output)
        }
        Err(error) => Err(SandboxFailure::from_anyhow(&error, logs, truncated_logs)),
    }
}

/// Runs the Boa VM body while the enclosing invocation slot is active.
async fn run_sandbox_body(
    config: &McpConfig,
    slot_id: u64,
    is_search: bool,
    raw_code: &str,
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
    boa.insert_data(slot_id);

    register_console(&mut boa)?;
    register_codemode(&mut boa, is_search)?;
    if is_search {
        inject_spec_global(&mut boa, slot_id)?;
    } else {
        register_linguist(&mut boa)?;
    }

    let normalized = normalize_code(raw_code);
    // Preserve valid JavaScript, including nested script source in write payloads.
    let script = parse_wrapped_script(&normalized, &mut boa).or_else(|original| {
        let stripped = strip_typescript_annotations(&normalized);
        if stripped == normalized {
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
    Ok(SandboxOutput {
        value,
        logs: Vec::new(),
        truncated_logs: 0,
        api_calls: 0,
    })
}

/// Normalizes model-authored code fences and default exports before parsing.
fn normalize_code(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    if text.starts_with("```") {
        if let Some(newline) = text.find('\n') {
            text = text[newline + 1..].to_string();
        }
        if let Some(index) = text.rfind("```") {
            text.truncate(index);
        }
        text = text.trim().to_string();
    }
    if let Some(rest) = text.strip_prefix("export default ") {
        text = rest.trim().to_string();
    }
    text
}

/// Injects the synchronous legacy `spec` global for search snippets.
fn inject_spec_global(boa: &mut Context, slot_id: u64) -> Result<()> {
    let spec_value = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let slot = borrow
            .get(&slot_id)
            .ok_or_else(|| anyhow!("inactive MCP host slot"))?;
        let mut cache = slot.spec_cache.borrow_mut();
        if cache.is_none() {
            *cache = Some(openapi_spec_for_policy(slot.policy));
        }
        cache.clone().ok_or_else(|| anyhow!("missing OpenAPI spec"))
    })?;
    let spec_val = JsValue::from_json(&spec_value, boa)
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
            boa,
        )
        .map_err(|err| anyhow!("failed to register global spec: {err}"))?;
    Ok(())
}

/// Parses user code first as an expression (e.g. `async () => { ... }`), falling back to
/// a statement body inside an async IIFE.
fn parse_wrapped_script(stripped: &str, boa: &mut Context) -> Result<boa_engine::Script> {
    let trimmed = stripped.trim().trim_end_matches(';');
    let expr_src = format!(
        "(async()=>{{const __target=({trimmed});return typeof __target===\"function\"?await __target():__target;}})()"
    );
    if let Ok(script) =
        boa_engine::Script::parse(Source::from_bytes(expr_src.as_bytes()), None, boa)
    {
        return Ok(script);
    }

    let stmt_src = format!("(async()=>{{{stripped}\n}})()");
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

/// Registers the `linguist` helper object on the execute sandbox.
fn register_linguist(boa: &mut Context) -> Result<()> {
    let linguist_obj = ObjectInitializer::new(boa)
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_linguist_request(args, ctx)),
            js_string!("request"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_linguist_op(args, ctx)),
            js_string!("op"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, ctx| js_codemode_spec(ctx)),
            js_string!("spec"),
            0,
        )
        .build();

    boa.register_global_property(js_string!("linguist"), linguist_obj, Attribute::READONLY)
        .map_err(|err| anyhow!("failed to register linguist global: {err}"))?;
    Ok(())
}

/// Registers the shared `codemode` discovery and request object.
fn register_codemode(boa: &mut Context, is_search: bool) -> Result<()> {
    let mut builder = ObjectInitializer::new(boa);
    builder
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_codemode_search(args, ctx)),
            js_string!("search"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_codemode_describe(args, ctx)),
            js_string!("describe"),
            1,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, _args, ctx| js_codemode_spec(ctx)),
            js_string!("spec"),
            0,
        )
        .function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_codemode_run(args, ctx)),
            js_string!("run"),
            1,
        );
    if !is_search {
        builder.function(
            NativeFunction::from_copy_closure(|_this, args, ctx| js_linguist_request(args, ctx)),
            js_string!("request"),
            1,
        );
    }
    let object = builder.build();
    boa.register_global_property(js_string!("codemode"), object, Attribute::READONLY)
        .map_err(|err| anyhow!("failed to register codemode global: {err}"))?;
    Ok(())
}

/// Resolves the active host slot ID from the JS context.
fn current_slot_id(ctx: &Context) -> std::result::Result<u64, JsNativeError> {
    ctx.get_data::<u64>()
        .copied()
        .ok_or_else(|| JsNativeError::typ().with_message("missing MCP host slot"))
}

/// Consumes one API-call budget slot and creates a receipt entry.
fn reserve_request_slot(
    slot: &McpHostSlot,
    req: &McpApiRequest,
) -> std::result::Result<(usize, bool), JsNativeError> {
    let used = slot.api_calls_used.get();
    if used >= slot.max_api_calls {
        return Err(JsNativeError::typ().with_message(format!(
            "api_call_limit_exceeded: maximum {} API calls per execution",
            slot.max_api_calls
        )));
    }
    let (index, write) = slot
        .receipts
        .start(req)
        .ok_or_else(|| JsNativeError::typ().with_message("MCP invocation already ended"))?;
    slot.api_calls_used.set(used + 1);
    Ok((index, write))
}

/// Wraps a JSON-encoding future into a JS promise resolving to parsed JSON.
fn resolve_json_promise(
    future: impl std::future::Future<Output = std::result::Result<String, JsNativeError>> + 'static,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let promise = JsPromise::from_future(
        async move {
            let encoded = future.await.map_err(Into::<boa_engine::JsError>::into)?;
            Ok(JsValue::new(js_string!(encoded)))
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

/// Encodes a successful response body or a structured error as JSON.
fn encode_api_outcome(
    body: &Value,
    status: u16,
    is_ok: bool,
    throw_on_error: bool,
) -> std::result::Result<String, JsNativeError> {
    if is_ok && throw_on_error {
        serde_json::to_string(body)
            .map_err(|err| JsNativeError::typ().with_message(format!("JSON encode error: {err}")))
    } else if is_ok {
        let envelope = json!({
            "ok": true,
            "status": status,
            "data": body,
        });
        serde_json::to_string(&envelope)
            .map_err(|err| JsNativeError::typ().with_message(format!("JSON encode error: {err}")))
    } else if !throw_on_error {
        let mut error = body.clone();
        let hint = crate::mcp::errors::classify_http_status(status);
        if let Some(object) = error.as_object_mut() {
            object
                .entry("status".to_string())
                .or_insert_with(|| json!(status));
            object
                .entry("code".to_string())
                .or_insert_with(|| json!(hint.0));
            object
                .entry("retryable".to_string())
                .or_insert_with(|| json!(hint.1));
        }
        let envelope = json!({
            "ok": false,
            "status": status,
            "error": error,
        });
        serde_json::to_string(&envelope)
            .map_err(|err| JsNativeError::typ().with_message(format!("JSON encode error: {err}")))
    } else {
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_else(|| body.get("error").and_then(Value::as_str).unwrap_or(""));
        Err(JsNativeError::typ().with_message(format!("HTTP {status}: {message} (body: {body})")))
    }
}

/// Native implementation of `await linguist.request({ method, path, query, body, throwOnError })`.
fn js_linguist_request(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let opt_val = args.get_or_undefined(0);
    let raw_json = js_value_to_serde_json(opt_val, ctx).map_err(|err| {
        JsNativeError::typ().with_message(format!("linguist.request options must be JSON: {err}"))
    })?;
    let Some(raw_object) = raw_json.as_object() else {
        return Err(JsNativeError::typ().with_message(format!(
            "linguist.request expects one options object {{method, path, query?, body?, throwOnError?}}; received {raw_json}"
        )).into());
    };
    let throw_on_error = raw_object
        .get("throwOnError")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if raw_object.get("method").is_none() || raw_object.get("path").is_none() {
        let mut error = format!(
            "invalid linguist.request options: expected {{method:'GET'|'POST'|'PUT'|'DELETE', path:'/api/v1/...', query?, body?}}; received {raw_json}"
        );
        if raw_object.get("op").is_some() {
            error.push_str(". Use linguist.op('operation.id', args) or execute({op:'...', args:{...}}) for typed operations.");
        }
        return Err(JsNativeError::typ().with_message(error).into());
    }
    let req: McpApiRequest = serde_json::from_value(raw_json).map_err(|err| {
        JsNativeError::typ().with_message(format!(
            "invalid linguist.request options: {err}; expected {{method, path, query?, body?, throwOnError?}}"
        ))
    })?;
    let slot_id = current_slot_id(ctx)?;
    let (state, main_handle, policy, receipts, index, write) = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let Some(slot) = borrow.get(&slot_id) else {
            return Err(JsNativeError::typ().with_message("inactive MCP host slot"));
        };
        let (index, write) = reserve_request_slot(slot, &req)?;
        Ok((
            slot.state.clone(),
            slot.main_handle.clone(),
            slot.policy,
            Arc::clone(&slot.receipts),
            index,
            write,
        ))
    })?;
    resolve_json_promise(
        async move {
            let resp = main_handle
                .spawn(async move { dispatch_api_request(&state, policy, req).await })
                .await
                .map_err(|err| {
                    JsNativeError::typ().with_message(format!("internal task join error: {err}"))
                })?;
            receipts.finish(index, write, &resp);
            encode_api_outcome(&resp.body, resp.status, resp.is_ok(), throw_on_error)
        },
        ctx,
    )
}

/// Native implementation of `await linguist.op(id, args?, options?)` and `await codemode.request(...)`.
#[allow(clippy::too_many_lines)]
fn js_linguist_op(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let first = args.get_or_undefined(0);
    let Some(id) = first
        .as_string()
        .map(boa_engine::JsString::to_std_string_escaped)
    else {
        return Err(JsNativeError::typ().with_message(
            "linguist.op expects an operation ID string, optionally followed by args and options",
        )
        .into());
    };
    let op_args = args.get_or_undefined(1);
    let op_args_json = if op_args.is_null_or_undefined() {
        None
    } else {
        Some(js_value_to_serde_json(op_args, ctx).map_err(|err| {
            JsNativeError::typ().with_message(format!("linguist.op args must be JSON: {err}"))
        })?)
    };
    let options = args.get_or_undefined(2);
    let options_json = if options.is_null_or_undefined() {
        json!({})
    } else {
        js_value_to_serde_json(options, ctx).map_err(|err| {
            JsNativeError::typ().with_message(format!("linguist.op options must be JSON: {err}"))
        })?
    };
    let throw_on_error = options_json
        .get("throwOnError")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let id_for_error = id.clone();
    let view = options_json
        .get("view")
        .and_then(Value::as_str)
        .map(str::to_string);
    let fields = options_json.get("fields").cloned();
    let slot_id = current_slot_id(ctx)?;
    let (state, main_handle, policy, receipts, index, write) = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let Some(slot) = borrow.get(&slot_id) else {
            return Err(JsNativeError::typ().with_message("inactive MCP host slot"));
        };
        let used = slot.api_calls_used.get();
        if used >= slot.max_api_calls {
            return Err(JsNativeError::typ().with_message(format!(
                "api_call_limit_exceeded: maximum {} API calls per execution",
                slot.max_api_calls
            )));
        }
        let canonical = crate::mcp::operations::resolve_operation_name(slot.policy, &id)
            .unwrap_or_else(|| id.clone());
        let write =
            !crate::mcp::operations::execute::operation_is_read_only(slot.policy, &canonical);
        let (index, write) = slot
            .receipts
            .start_typed(&canonical, write)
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
    resolve_json_promise(
        async move {
            let result = main_handle
                .spawn(async move {
                    execute_operation(
                        &state,
                        policy,
                        &id,
                        op_args_json.as_ref(),
                        view.as_deref(),
                        fields.as_ref(),
                    )
                    .await
                })
                .await
                .map_err(|err| {
                    JsNativeError::typ().with_message(format!("internal task join error: {err}"))
                })?;
            match result {
                Ok(response) => {
                    receipts.finish(index, write, &response);
                    encode_api_outcome(
                        &response.body,
                        response.status,
                        response.is_ok(),
                        throw_on_error,
                    )
                }
                Err(error) => {
                    let failed = crate::mcp::dispatcher::McpApiResponse {
                        status: 400,
                        body: json!({"error": "invalid_operation", "message": error.to_string()}),
                    };
                    receipts.finish(index, write, &failed);
                    Err(JsNativeError::typ()
                        .with_message(format!("operation '{id_for_error}' failed: {error}")))
                }
            }
        },
        ctx,
    )
}

/// Native implementation of `await codemode.spec()`.
fn js_codemode_spec(ctx: &mut Context) -> JsResult<JsValue> {
    let slot_id = current_slot_id(ctx)?;
    let spec_value = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let Some(slot) = borrow.get(&slot_id) else {
            return Err(JsNativeError::typ().with_message("inactive MCP host slot"));
        };
        let mut cache = slot.spec_cache.borrow_mut();
        if cache.is_none() {
            *cache = Some(openapi_spec_for_policy(slot.policy));
        }
        cache
            .clone()
            .ok_or_else(|| JsNativeError::typ().with_message("missing OpenAPI spec"))
    })?;
    resolve_json_promise(async move { Ok(spec_value.to_string()) }, ctx)
}

/// Native implementation of `await codemode.search(query, options?)`.
fn js_codemode_search(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(query) = args
        .get_or_undefined(0)
        .as_string()
        .map(boa_engine::JsString::to_std_string_escaped)
    else {
        return Err(JsNativeError::typ()
            .with_message(
                "codemode.search expects a query string, optionally followed by {detail?, limit?}",
            )
            .into());
    };
    let options = if args.get_or_undefined(1).is_null_or_undefined() {
        json!({})
    } else {
        js_value_to_serde_json(args.get_or_undefined(1), ctx).map_err(|err| {
            JsNativeError::typ()
                .with_message(format!("codemode.search options must be JSON: {err}"))
        })?
    };
    let detail = options
        .get("detail")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let limit = parse_search_limit(options.get("limit"))
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;
    let slot_id = current_slot_id(ctx)?;
    let policy = MCP_SLOTS.with(|map| map.borrow().get(&slot_id).map(|slot| slot.policy));
    let Some(policy) = policy else {
        return Err(JsNativeError::typ()
            .with_message("inactive MCP host slot")
            .into());
    };
    let result = discover_operations(policy, &query, detail, limit)
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;
    resolve_json_promise(async move { Ok(result.to_string()) }, ctx)
}

/// Native implementation of `await codemode.describe(operation)`.
fn js_codemode_describe(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(operation) = args
        .get_or_undefined(0)
        .as_string()
        .map(boa_engine::JsString::to_std_string_escaped)
    else {
        return Err(JsNativeError::typ()
            .with_message("codemode.describe expects an operation ID string")
            .into());
    };
    let slot_id = current_slot_id(ctx)?;
    let policy = MCP_SLOTS.with(|map| map.borrow().get(&slot_id).map(|slot| slot.policy));
    let Some(policy) = policy else {
        return Err(JsNativeError::typ()
            .with_message("inactive MCP host slot")
            .into());
    };
    let value = describe_operation(policy, &operation).unwrap_or(Value::Null);
    resolve_json_promise(async move { Ok(value.to_string()) }, ctx)
}

/// Native implementation of `await codemode.run(recipeName, args?)`.
fn js_codemode_run(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(name) = args
        .get_or_undefined(0)
        .as_string()
        .map(boa_engine::JsString::to_std_string_escaped)
    else {
        return Err(JsNativeError::typ()
            .with_message("codemode.run expects a recipe name: health, recent-errors, provider-models, or billing-attempts")
            .into());
    };
    let run_args = args.get_or_undefined(1);
    let run_args_json = if run_args.is_null_or_undefined() {
        None
    } else {
        Some(js_value_to_serde_json(run_args, ctx).map_err(|err| {
            JsNativeError::typ().with_message(format!("codemode.run args must be JSON: {err}"))
        })?)
    };
    let name_for_error = name.clone();
    let slot_id = current_slot_id(ctx)?;
    let (state, main_handle, policy) = MCP_SLOTS.with(|map| {
        let borrow = map.borrow();
        let Some(slot) = borrow.get(&slot_id) else {
            return Err(JsNativeError::typ().with_message("inactive MCP host slot"));
        };
        let used = slot.api_calls_used.get();
        if used >= slot.max_api_calls {
            return Err(JsNativeError::typ().with_message(format!(
                "api_call_limit_exceeded: maximum {} API calls per execution",
                slot.max_api_calls
            )));
        }
        slot.api_calls_used.set(used + 1);
        Ok((slot.state.clone(), slot.main_handle.clone(), slot.policy))
    })?;
    resolve_json_promise(
        async move {
            let result = main_handle
                .spawn(
                    async move { run_recipe(&state, policy, &name, run_args_json.as_ref()).await },
                )
                .await
                .map_err(|err| {
                    JsNativeError::typ().with_message(format!("internal task join error: {err}"))
                })?;
            match result {
                Ok(value) => Ok(value.to_string()),
                Err(error) => Err(JsNativeError::typ()
                    .with_message(format!("recipe '{name_for_error}' failed: {error}"))),
            }
        },
        ctx,
    )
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
