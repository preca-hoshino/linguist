//! Bounded, asynchronous metadata-only script invocation logging.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::models::{CompiledScriptUnit, ScriptOwner};
use crate::realtime::{RealtimeHub, RealtimeSignal};

/// One actual invocation, without source code, payloads, or credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLog {
    /// Stable invocation identity shared by live and persisted rows.
    pub invocation_id: Uuid,
    /// Invocation trigger timestamp.
    pub started_at: DateTime<Utc>,
    /// Actual worker execution start, absent during queueing.
    pub execution_started_at: Option<DateTime<Utc>>,
    /// Terminal timestamp, if any.
    pub completed_at: Option<DateTime<Utc>>,
    /// Lifecycle phase.
    pub status: String,
    /// Executing time, excluding admission and queue waits.
    pub duration_ms: Option<f64>,
    /// Script identity.
    pub script_id: String,
    /// Display name at execution time.
    pub script_name: String,
    /// Filename slug at execution time.
    pub script_slug: String,
    /// Immutable owner display snapshot.
    pub owner: ScriptOwner,
    /// Actual invoked entry point.
    pub hook: String,
    /// Execution domain (`model` or `mcp`).
    #[serde(default = "default_domain")]
    pub domain: String,
    /// Validated probe action only, never arbitrary script output.
    #[serde(default)]
    pub decision: Option<String>,
    /// Related root request, when known.
    pub request_uid: Option<Uuid>,
    /// Safe failure category, never raw exception text.
    pub error_category: Option<String>,
    /// Safe, bounded diagnostic summary without untrusted exception contents.
    pub error_message: Option<String>,
    /// Whether the original thrown exception was intentionally suppressed.
    pub error_detail_suppressed: bool,
}

/// Default domain for deserialized script logs.
fn default_domain() -> String {
    "model".to_string()
}

/// Nonblocking handle shared with gateway workers.
#[derive(Debug, Clone)]
pub struct ScriptLogSink {
    /// Shared bounded state.
    inner: Arc<Inner>,
}

/// Shared bounded live snapshot, queues and loss counters.
#[derive(Debug)]
struct Inner {
    /// Recent invocation snapshots.
    live: Mutex<HashMap<Uuid, ScriptLog>>,
    /// Queue for successful invocations.
    normal: mpsc::Sender<ScriptLog>,
    /// Reserved queue for failed invocations.
    failures: mpsc::Sender<ScriptLog>,
    /// Number of omitted records.
    dropped: AtomicU64,
    /// Authenticated realtime signal bus.
    realtime: Arc<RealtimeHub>,
    /// Pending coalesced update flag.
    dirty: AtomicBool,
    /// Shutdown request sent after HTTP and billing are drained.
    shutdown: Mutex<Option<oneshot::Sender<oneshot::Sender<()>>>>,
}

impl ScriptLogSink {
    /// Creates isolated bounded queues and starts the database writer.
    #[must_use]
    pub fn spawn(pool: PgPool, realtime: Arc<RealtimeHub>) -> Self {
        let (normal, normal_rx) = mpsc::channel(1024);
        let (failures, failures_rx) = mpsc::channel(256);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let inner = Arc::new(Inner {
            live: Mutex::new(HashMap::new()),
            normal,
            failures,
            dropped: AtomicU64::new(0),
            realtime,
            dirty: AtomicBool::new(false),
            shutdown: Mutex::new(Some(shutdown_tx)),
        });
        let notifier = Arc::downgrade(&inner);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(500));
            loop {
                tick.tick().await;
                let Some(notifier) = notifier.upgrade() else {
                    break;
                };
                if notifier.dirty.swap(false, Ordering::Relaxed) {
                    notifier.realtime.emit(RealtimeSignal::ScriptLogsChanged);
                }
            }
        });
        tokio::spawn(writer(
            pool,
            normal_rx,
            failures_rx,
            shutdown_rx,
            Arc::clone(&inner),
        ));
        Self { inner }
    }

    /// Flushes queued terminal records during graceful shutdown.
    pub async fn flush_and_shutdown(&self, timeout: Duration) {
        let sender = self
            .inner
            .shutdown
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(sender) = sender {
            let (tx, rx) = oneshot::channel();
            if sender.send(tx).is_ok() {
                let _ = tokio::time::timeout(timeout, rx).await;
            }
        }
    }

    /// Records a real script invocation when its catalog owner is known.
    #[must_use]
    pub fn start(
        &self,
        unit: &CompiledScriptUnit,
        hook: &str,
        request_uid: Option<Uuid>,
    ) -> Option<Invocation> {
        let owner = unit.owner.as_ref()?.clone();
        let domain = if owner.kind.starts_with("mcp") || hook.starts_with("onMcp") {
            "mcp".to_string()
        } else {
            "model".to_string()
        };
        let item = ScriptLog {
            invocation_id: Uuid::new_v4(),
            started_at: Utc::now(),
            execution_started_at: None,
            completed_at: None,
            status: "received".into(),
            duration_ms: None,
            script_id: unit.id.clone(),
            script_name: unit.name.clone(),
            script_slug: unit.slug.clone(),
            owner,
            hook: hook.to_string(),
            domain,
            decision: None,
            request_uid,
            error_category: None,
            error_message: None,
            error_detail_suppressed: false,
        };
        self.publish(item.clone());
        Some(Invocation {
            sink: self.clone(),
            item,
            started: Arc::new(Mutex::new(None)),
            finished: false,
        })
    }

    /// Returns a bounded snapshot, including recently completed rows awaiting persistence.
    #[must_use]
    pub fn snapshot(&self) -> Vec<ScriptLog> {
        let Ok(mut live) = self.inner.live.lock() else {
            return Vec::new();
        };
        let cutoff = Utc::now() - chrono::Duration::seconds(60);
        live.retain(|_, item| item.completed_at.is_none_or(|time| time >= cutoff));
        live.values().cloned().collect()
    }

    /// Number of dropped log events since process startup.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::Relaxed)
    }

    /// Updates the live snapshot and schedules a throttled subscription refresh.
    fn publish(&self, item: ScriptLog) {
        if let Ok(mut live) = self.inner.live.lock() {
            if live.len() >= 1024 && !live.contains_key(&item.invocation_id) {
                let oldest = live
                    .values()
                    .min_by_key(|v| (v.completed_at.is_none(), v.started_at))
                    .map(|v| v.invocation_id);
                if let Some(oldest) = oldest {
                    if live
                        .get(&oldest)
                        .is_some_and(|row| row.completed_at.is_none())
                    {
                        self.inner.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    live.remove(&oldest);
                }
            }
            live.insert(item.invocation_id, item);
        }
        self.inner.dirty.store(true, Ordering::Relaxed);
    }
}

/// A single invocation guard; cancellation becomes a terminal failed record.
#[derive(Debug)]
pub struct Invocation {
    /// Observer that owns this invocation.
    sink: ScriptLogSink,
    /// Current metadata snapshot.
    item: ScriptLog,
    /// Shared worker execution clock.
    started: Arc<Mutex<Option<Instant>>>,
    /// Whether a terminal record was emitted.
    finished: bool,
}

impl Invocation {
    /// Store a validated decision tag.
    pub fn health_decision(&mut self, action: &str) {
        self.item.decision = Some(action.into());
    }
    /// Updates the visible phase without starting the execution clock.
    pub fn phase(&mut self, phase: &str) {
        self.item.status = phase.to_string();
        self.sink.publish(self.item.clone());
    }

    /// Returns a marker the worker uses when it actually starts the invocation.
    #[must_use]
    pub fn marker(&self) -> ExecutionMarker {
        ExecutionMarker {
            sink: self.sink.clone(),
            id: self.item.invocation_id,
            started: Arc::clone(&self.started),
        }
    }

    /// Marks a billing hook as executing on its worker.
    pub fn running(&mut self) {
        self.marker().running();
    }

    /// Finalizes exactly once using a safe error category.
    pub fn finish(&mut self, success: bool, category: Option<&str>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.item.status = if success { "completed" } else { "failed" }.to_string();
        self.item.completed_at = Some(Utc::now());
        self.item.duration_ms = self
            .started
            .lock()
            .ok()
            .and_then(|started| started.map(|t| t.elapsed().as_secs_f64() * 1000.0));
        self.item.error_category = category.map(str::to_string);
        self.item.error_message = category.map(error_description).map(str::to_string);
        self.item.error_detail_suppressed = matches!(
            category,
            Some("runtime_error" | "script_error" | "network_error")
        );
        self.sink.publish(self.item.clone());
        let queue = if success {
            &self.sink.inner.normal
        } else {
            &self.sink.inner.failures
        };
        if queue.try_send(self.item.clone()).is_err() {
            self.sink.inner.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Maps runtime errors to trusted descriptions, never to script-controlled text.
#[must_use]
pub fn classify_error(error: &anyhow::Error) -> &'static str {
    let message = format!("{error:#}").to_ascii_lowercase();
    if message.contains("admission") {
        "admission_failed"
    } else if message.contains("timeout") || message.contains("exceeded") {
        "timeout"
    } else if message.contains("not json-serializable")
        || message.contains("action")
        || message.contains("returned a promise")
        || message.contains("did not return a promise")
    {
        "invalid_result"
    } else if message.contains("runtime error") {
        "runtime_error"
    } else if message.contains("network") || message.contains("http") {
        "network_error"
    } else {
        "script_error"
    }
}

/// Public-safe diagnostic for a classified failure.
fn error_description(category: &str) -> &'static str {
    match category {
        "cancelled" => "执行已取消",
        "admission_failed" => "运行队列已满或不可用",
        "timeout" => "执行超时",
        "invalid_result" => "返回值不符合入口约定",
        "runtime_error" => "脚本运行异常",
        "network_error" => "网络调用失败",
        _ => "脚本执行失败",
    }
}

/// Lightweight worker-side start signal for a tracked invocation.
#[derive(Debug, Clone)]
pub struct ExecutionMarker {
    /// Observer containing the live row.
    sink: ScriptLogSink,
    /// Unique invocation identity.
    id: Uuid,
    /// Shared worker execution clock.
    started: Arc<Mutex<Option<Instant>>>,
}

impl ExecutionMarker {
    /// Starts the execution clock after admission and worker dispatch.
    pub fn running(&self) {
        if let Ok(mut started) = self.started.lock() {
            *started = Some(Instant::now());
        }
        if let Ok(mut live) = self.sink.inner.live.lock()
            && let Some(item) = live.get_mut(&self.id)
            && item.completed_at.is_none()
        {
            item.status = "transferring".into();
            item.execution_started_at = Some(Utc::now());
            self.sink.inner.dirty.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Invocation {
    fn drop(&mut self) {
        self.finish(false, Some("cancelled"));
    }
}

/// Writes terminal logs in bounded batches; failure never blocks a gateway hook.
async fn writer(
    pool: PgPool,
    mut normal: mpsc::Receiver<ScriptLog>,
    mut failures: mpsc::Receiver<ScriptLog>,
    mut shutdown: oneshot::Receiver<oneshot::Sender<()>>,
    inner: Arc<Inner>,
) {
    let mut cleanup = tokio::time::interval(Duration::from_secs(3600));
    loop {
        let first = tokio::select! {
            biased;
            ack = &mut shutdown => {
                normal.close(); failures.close();
                let mut remaining = Vec::with_capacity(64);
                while let Ok(item) = failures.try_recv().or_else(|_| normal.try_recv()) {
                    remaining.push(item);
                    if remaining.len() == 64 { persist_or_count(&pool, &remaining, &inner).await; remaining.clear(); }
                }
                if !remaining.is_empty() { persist_or_count(&pool, &remaining, &inner).await; }
                if let Ok(ack) = ack { let _ = ack.send(()); }
                break;
            }
            Some(item) = failures.recv() => item,
            Some(item) = normal.recv() => item,
            _ = cleanup.tick() => {
                if let Err(err) = sqlx::query("DELETE FROM script_execution_logs WHERE started_at < now() - interval '7 days'").execute(&pool).await {
                    tracing::warn!(error = %err, "script log retention cleanup failed");
                }
                continue;
            }
            else => break,
        };
        let mut batch = vec![first];
        while batch.len() < 64 {
            if let Ok(item) = failures.try_recv().or_else(|_| normal.try_recv()) {
                batch.push(item);
            } else {
                break;
            }
        }
        persist_or_count(&pool, &batch, &inner).await;
    }
}

/// Persists a batch or accounts for all omitted entries.
async fn persist_or_count(pool: &PgPool, batch: &[ScriptLog], inner: &Inner) {
    if let Err(err) = persist_batch(pool, batch).await {
        inner.dropped.fetch_add(
            u64::try_from(batch.len()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        tracing::warn!(error = %err, count = batch.len(), "script log batch could not be persisted");
    }
}

/// Inserts one terminal batch idempotently.
async fn persist_batch(pool: &PgPool, batch: &[ScriptLog]) -> Result<(), sqlx::Error> {
    let mut q = QueryBuilder::<Postgres>::new(
        "INSERT INTO script_execution_logs (invocation_id, started_at, completed_at, status, duration_ms, script_id, script_name, script_slug, owner_type, owner_id, owner_name, owner_slug, owner_icon, parent_id, parent_name, parent_slug, parent_icon, hook, domain, request_uid, error_category, error_message, decision) ",
    );
    q.push_values(batch, |mut b, v| {
        let parent = v.owner.parent.as_ref();
        let domain = if v.owner.kind.starts_with("mcp") || v.hook.starts_with("onMcp") {
            "mcp"
        } else {
            v.domain.as_str()
        };
        b.push_bind(v.invocation_id)
            .push_bind(v.started_at)
            .push_bind(v.completed_at)
            .push_bind(&v.status)
            .push_bind(v.duration_ms)
            .push_bind(&v.script_id)
            .push_bind(&v.script_name)
            .push_bind(&v.script_slug)
            .push_bind(&v.owner.kind)
            .push_bind(&v.owner.entity.id)
            .push_bind(&v.owner.entity.name)
            .push_bind(&v.owner.entity.slug)
            .push_bind(&v.owner.entity.icon)
            .push_bind(parent.map(|p| &p.id))
            .push_bind(parent.map(|p| &p.name))
            .push_bind(parent.map(|p| &p.slug))
            .push_bind(parent.map(|p| &p.icon))
            .push_bind(&v.hook)
            .push_bind(domain)
            .push_bind(v.request_uid)
            .push_bind(&v.error_category)
            .push_bind(&v.error_message)
            .push_bind(&v.decision);
    });
    q.push(" ON CONFLICT (invocation_id) DO NOTHING");
    q.build().execute(pool).await?;
    Ok(())
}
