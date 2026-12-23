//! In-process real-time event bus (`RealtimeHub`) with optional Redis Pub/Sub cross-instance
//! bridging and graceful shutdown coordination for WebSocket connections.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast, watch};
use tracing::{info, warn};
use uuid::Uuid;

use crate::redis_store::RedisStore;

/// Broadcast channel capacity for internal real-time signals.
const BROADCAST_CAPACITY: usize = 256;

/// Default model type string for backward-compatible deserialization.
fn default_chat_model_type() -> String {
    "chat".to_string()
}

/// A compact, non-sensitive snapshot of one in-flight client request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRequest {
    /// Root request identifier shared by all attempts.
    pub request_uid: Uuid,
    /// Current attempt identifier, absent until a candidate is selected.
    pub attempt_uid: Option<Uuid>,
    /// Monotonically increasing revision for this request.
    pub version: u64,
    /// Current request stage.
    pub phase: String,
    /// Request creation time.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Most recent stage change.
    pub updated_at: chrono::DateTime<chrono::Utc>,
    /// Project identifiers and presentation fields.
    pub project_id: String,
    /// Project slug.
    pub project_slug: String,
    /// Project name.
    pub project_name: String,
    /// Project icon.
    pub project_icon: String,
    /// Project model ID.
    pub call_model_id: String,
    /// Project model slug.
    pub call_model_slug: String,
    /// Project model name.
    pub call_model_name: String,
    /// Project model icon.
    pub call_model_icon: String,
    /// Matched rule, available after route selection.
    #[serde(default)]
    pub route_rule_id: Option<String>,
    /// Matched rule name.
    #[serde(default)]
    pub route_rule_name: Option<String>,
    /// Matched rule icon.
    #[serde(default)]
    pub route_rule_icon: Option<String>,
    /// Provider ID once selected.
    pub provider_id: String,
    /// Provider slug.
    pub provider_slug: String,
    /// Provider name.
    pub provider_name: String,
    /// Provider icon.
    pub provider_icon: String,
    /// Provider model ID.
    pub model_id: String,
    /// Provider model slug.
    pub model_slug: String,
    /// Provider model name.
    pub model_name: String,
    /// Provider model icon.
    pub model_icon: String,
    /// One-based attempt number, or zero before routing.
    pub attempt_index: u16,
    /// Final HTTP status, when known.
    pub status_code: Option<u16>,
    /// Safe failure category, without upstream error bodies or secrets.
    pub error_category: Option<String>,
    /// Canonical model type (`chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default = "default_chat_model_type")]
    pub model_type: String,
    /// Whether the client requested streaming.
    pub is_stream: bool,
}

/// Compact non-sensitive snapshot of one in-flight MCP gateway request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMcpRequest {
    /// Root request identifier.
    pub request_uid: Uuid,
    /// Current attempt identifier.
    pub attempt_uid: Option<Uuid>,
    /// Monotonic revision.
    pub version: u64,
    /// Current lifecycle phase.
    pub phase: String,
    /// Request creation time.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Most recent update time.
    pub updated_at: chrono::DateTime<chrono::Utc>,
    /// Endpoint ID.
    pub mcp_endpoint_id: String,
    /// Endpoint slug.
    pub mcp_endpoint_slug: String,
    /// Endpoint name.
    pub mcp_endpoint_name: String,
    /// Endpoint icon.
    pub mcp_endpoint_icon: String,
    /// Server ID.
    pub mcp_server_id: String,
    /// Server slug.
    pub mcp_server_slug: String,
    /// Server name.
    pub mcp_server_name: String,
    /// Server icon.
    pub mcp_server_icon: String,
    /// Transport protocol (`streamable_http`, `sse`, `stdio`, `builtin`).
    pub transport_type: String,
    /// JSON-RPC method.
    pub rpc_method: String,
    /// Business call or protocol frame.
    pub call_kind: String,
    /// Tool name if applicable.
    pub tool_name: Option<String>,
    /// 1-based attempt index.
    pub attempt_index: u16,
    /// Whether the selected server is a fallback.
    pub is_fallback: bool,
    /// Final HTTP status code.
    pub status_code: Option<u16>,
    /// Three-layer error classification.
    pub error_layer: Option<String>,
    /// Whether the response used SSE streaming.
    pub is_stream: bool,
}

/// Real-time domain signal emitted by gateway subsystems and consumed by active WebSocket sessions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RealtimeSignal {
    /// One or more request telemetry records were persisted to PostgreSQL.
    LogsPersisted {
        /// Number of persisted records in the committed batch.
        count: u64,
    },
    /// One or more MCP telemetry records were persisted to PostgreSQL.
    McpLogsPersisted {
        /// Number of persisted MCP records in the committed batch.
        count: u64,
    },
    /// A live request changed phase or target (local instance only).
    RequestLifecycle {
        /// Latest version of the request snapshot.
        item: Box<LiveRequest>,
    },
    /// A live MCP request changed phase or target (local instance only).
    McpRequestLifecycle {
        /// Latest version of the MCP request snapshot.
        item: Box<LiveMcpRequest>,
    },
    /// Coalesced script invocation metadata update.
    ScriptLogsChanged,
    /// A new 5-second runtime metrics sample was collected.
    RuntimeSampled,
    /// The active configuration catalog revision changed.
    CatalogChanged {
        /// New catalog revision number.
        revision: i64,
    },
    /// Exchange rates in `catalog_state.billing_fx_rates` were updated.
    BillingFxUpdated,
    /// An admin session was explicitly revoked via logout.
    SessionRevoked {
        /// Revoked session identifier.
        session_id: Uuid,
    },
}

impl RealtimeSignal {
    /// Returns whether this signal should be bridged across instances via Redis Pub/Sub.
    const fn is_cross_instance(&self) -> bool {
        matches!(
            self,
            Self::LogsPersisted { .. }
                | Self::McpLogsPersisted { .. }
                | Self::CatalogChanged { .. }
                | Self::BillingFxUpdated
                | Self::SessionRevoked { .. }
        )
    }
}

/// Redis Pub/Sub wire envelope carrying origin `instance_id` to prevent self-echo loops.
#[derive(Debug, Serialize, Deserialize)]
struct RedisSignalEnvelope {
    /// Originating gateway instance UUID.
    instance_id: Uuid,
    /// Propagated real-time signal.
    signal: RealtimeSignal,
}

/// Shared real-time event hub stored on `AppState`.
#[derive(Debug)]
pub struct RealtimeHub {
    /// Process-unique instance identifier for Redis Pub/Sub deduplication.
    instance_id: Uuid,
    /// In-process broadcast channel for subscribed WebSocket connections.
    tx: broadcast::Sender<RealtimeSignal>,
    /// Current count of active WebSocket connections.
    active_ws: AtomicUsize,
    /// Graceful shutdown signal sender (`true` = shutting down).
    shutdown_tx: watch::Sender<bool>,
    /// Graceful shutdown signal receiver template.
    shutdown_rx: watch::Receiver<bool>,
    /// Optional Redis store for cross-instance Pub/Sub signal bridging.
    redis: Mutex<Option<RedisStore>>,
    /// Bounded process-local request snapshots, including recently finished requests.
    requests: StdMutex<HashMap<Uuid, LiveRequest>>,
    /// Bounded process-local MCP request snapshots.
    mcp_requests: StdMutex<HashMap<Uuid, LiveMcpRequest>>,
}

impl Default for RealtimeHub {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Self {
            instance_id: Uuid::new_v4(),
            tx,
            active_ws: AtomicUsize::new(0),
            shutdown_tx,
            shutdown_rx,
            redis: Mutex::new(None),
            requests: StdMutex::new(HashMap::new()),
            mcp_requests: StdMutex::new(HashMap::new()),
        }
    }
}

impl RealtimeHub {
    /// Creates a new `RealtimeHub`.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Returns the Redis Pub/Sub channel name for cross-instance real-time signals.
    #[must_use]
    pub fn redis_channel(redis: &RedisStore) -> String {
        redis.key("sys:realtime_events")
    }

    /// Attaches Redis and spawns the background Pub/Sub subscriber when `pubsub_enabled` is true.
    pub async fn attach_redis(self: &Arc<Self>, redis: Option<RedisStore>) {
        let Some(store) = redis else {
            return;
        };
        if !store.pubsub_enabled() {
            return;
        }
        {
            let mut guard = self.redis.lock().await;
            *guard = Some(store.clone());
        }
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            subscribe_redis_signals(hub, store).await;
        });
    }

    /// Subscribes to the in-process broadcast stream of [`RealtimeSignal`] events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<RealtimeSignal> {
        self.tx.subscribe()
    }

    /// Subscribes to the graceful shutdown watch channel.
    #[must_use]
    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_rx.clone()
    }

    /// Signals all active WebSocket connections to close cleanly during server shutdown.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Returns the current number of active WebSocket connections.
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_ws.load(Ordering::Relaxed)
    }

    /// Attempts to reserve a WebSocket connection slot up to `max_connections`.
    #[must_use]
    pub fn try_enter_connection(&self, max_connections: usize) -> bool {
        let limit = max_connections.max(1);
        let mut current = self.active_ws.load(Ordering::Relaxed);
        loop {
            if current >= limit {
                return false;
            }
            match self.active_ws.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    /// Releases a previously reserved WebSocket connection slot.
    pub fn leave_connection(&self) {
        let _ = self
            .active_ws
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |val| {
                Some(val.saturating_sub(1))
            });
    }

    /// Returns a bounded snapshot of live MCP requests.
    #[must_use]
    pub fn mcp_request_snapshot(&self) -> Vec<LiveMcpRequest> {
        let Ok(mut map) = self.mcp_requests.lock() else {
            return Vec::new();
        };
        let now = chrono::Utc::now();
        map.retain(|_, item| {
            let seconds = if matches!(item.phase.as_str(), "completed" | "failed") {
                60
            } else {
                7200
            };
            (now - item.updated_at).num_seconds() < seconds
        });
        let mut items: Vec<LiveMcpRequest> = map.values().cloned().collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.created_at));
        items
    }

    /// Registers a new live MCP request and broadcasts it.
    pub fn start_mcp_request(self: &Arc<Self>, item: LiveMcpRequest) {
        if let Ok(mut map) = self.mcp_requests.lock() {
            if map.len() >= 256
                && let Some(evict) = map
                    .iter()
                    .min_by_key(|(_, v)| {
                        (
                            !matches!(v.phase.as_str(), "completed" | "failed"),
                            v.updated_at,
                        )
                    })
                    .map(|(k, _)| *k)
            {
                map.remove(&evict);
            }
            map.insert(item.request_uid, item.clone());
        }
        self.emit(RealtimeSignal::McpRequestLifecycle {
            item: Box::new(item),
        });
    }

    /// Updates an existing live MCP request snapshot and broadcasts it.
    pub fn update_mcp_request(
        self: &Arc<Self>,
        request_uid: Uuid,
        f: impl FnOnce(&mut LiveMcpRequest),
    ) {
        let updated = if let Ok(mut map) = self.mcp_requests.lock()
            && let Some(item) = map.get_mut(&request_uid)
        {
            f(item);
            item.version = item.version.saturating_add(1);
            item.updated_at = chrono::Utc::now();
            Some(item.clone())
        } else {
            None
        };
        if let Some(item) = updated {
            self.emit(RealtimeSignal::McpRequestLifecycle {
                item: Box::new(item),
            });
        }
    }

    /// Returns a bounded snapshot for new or reconnected subscribers.
    #[must_use]
    pub fn live_requests(&self) -> Vec<LiveRequest> {
        let Ok(mut requests) = self.requests.lock() else {
            return Vec::new();
        };
        Self::prune_requests(&mut requests);
        requests.values().cloned().collect()
    }

    /// Discards expired snapshots and limits memory under sustained traffic.
    fn prune_requests(requests: &mut HashMap<Uuid, LiveRequest>) {
        let now = chrono::Utc::now();
        requests.retain(|_, item| {
            let max_age = if matches!(item.phase.as_str(), "completed" | "failed") {
                60
            } else {
                7200
            };
            (now - item.updated_at).num_seconds() < max_age
        });
        while requests.len() > 1024 {
            if let Some(id) = requests
                .values()
                .min_by_key(|item| item.updated_at)
                .map(|item| item.request_uid)
            {
                requests.remove(&id);
            } else {
                break;
            }
        }
    }

    /// Starts tracking a request after authentication and basic input validation.
    pub fn start_request(self: &Arc<Self>, item: LiveRequest) {
        if let Ok(mut requests) = self.requests.lock() {
            requests.insert(item.request_uid, item.clone());
            Self::prune_requests(&mut requests);
            self.emit(RealtimeSignal::RequestLifecycle {
                item: Box::new(item),
            });
        }
    }

    /// Mutates a request atomically and emits a versioned snapshot.
    pub fn update_request(self: &Arc<Self>, id: Uuid, update: impl FnOnce(&mut LiveRequest)) {
        let Ok(mut requests) = self.requests.lock() else {
            return;
        };
        let Some(item) = requests.get_mut(&id) else {
            return;
        };
        if matches!(item.phase.as_str(), "completed" | "failed") {
            return;
        }
        update(item);
        item.version = item.version.saturating_add(1);
        item.updated_at = chrono::Utc::now();
        // Publish while holding the registry lock so concurrent updates cannot be
        // delivered out of revision order on the local broadcast channel.
        self.emit(RealtimeSignal::RequestLifecycle {
            item: Box::new(item.clone()),
        });
    }

    /// Broadcasts a signal locally and, if configured, publishes cross-instance signals to Redis.
    pub fn emit(self: &Arc<Self>, signal: RealtimeSignal) {
        let _ = self.tx.send(signal.clone());
        if !signal.is_cross_instance() {
            return;
        }
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let store = { hub.redis.lock().await.clone() };
            let Some(redis) = store else {
                return;
            };
            let envelope = RedisSignalEnvelope {
                instance_id: hub.instance_id,
                signal,
            };
            let Ok(payload) = serde_json::to_string(&envelope) else {
                return;
            };
            let channel = Self::redis_channel(&redis);
            if let Err(err) = redis.publish(&channel, &payload).await {
                warn!(%channel, error = %err, "failed to publish real-time signal to Redis");
            }
        });
    }
}

/// Subscribes to Redis Pub/Sub real-time events from sibling gateway instances.
async fn subscribe_redis_signals(hub: Arc<RealtimeHub>, redis: RedisStore) {
    let channel = RealtimeHub::redis_channel(&redis);
    let mut shutdown_rx = hub.subscribe_shutdown();
    loop {
        if *shutdown_rx.borrow() {
            return;
        }
        match redis.subscribe(&channel).await {
            Ok(mut pubsub) => {
                info!(%channel, "subscribed to Redis real-time events channel");
                let mut stream = pubsub.on_message();
                loop {
                    tokio::select! {
                        maybe_msg = stream.next() => {
                            let Some(msg) = maybe_msg else {
                                break;
                            };
                            let Ok(raw) = msg.get_payload::<String>() else {
                                continue;
                            };
                            if let Ok(env) = serde_json::from_str::<RedisSignalEnvelope>(&raw)
                                && env.instance_id != hub.instance_id
                            {
                                let _ = hub.tx.send(env.signal);
                            }
                        }
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                return;
                            }
                        }
                    }
                }
                warn!(%channel, "Redis real-time Pub/Sub stream ended; reconnecting");
            }
            Err(err) => {
                warn!(%channel, error = %err, "Redis real-time Pub/Sub subscribe failed; retrying");
            }
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    return;
                }
            }
        }
    }
}
