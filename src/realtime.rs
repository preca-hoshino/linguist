//! In-process real-time event bus (`RealtimeHub`) with optional Redis Pub/Sub cross-instance
//! bridging and graceful shutdown coordination for WebSocket connections.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast, watch};
use tracing::{info, warn};
use uuid::Uuid;

use crate::redis_store::RedisStore;

/// Broadcast channel capacity for internal real-time signals.
const BROADCAST_CAPACITY: usize = 256;

/// Real-time domain signal emitted by gateway subsystems and consumed by active WebSocket sessions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RealtimeSignal {
    /// One or more request telemetry records were persisted to PostgreSQL.
    LogsPersisted {
        /// Number of persisted records in the committed batch.
        count: u64,
    },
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
