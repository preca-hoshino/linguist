//! Wire protocol definitions for the `/api/v1/ws` multiplexed real-time channel.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current WebSocket application protocol version.
pub(super) const PROTOCOL_VERSION: u8 = 1;

/// Inbound frame sent from the browser client to the gateway.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum ClientFrame {
    /// One-shot RPC request (reads or CSRF-protected writes).
    Req {
        /// Client-generated correlation ID echoed in `ServerFrame::Res`.
        id: String,
        /// RPC method name (e.g. `stats.overview`, `catalog.update`).
        method: String,
        /// Optional JSON parameters object.
        #[serde(default)]
        params: Value,
        /// CSRF token required for state-changing write methods.
        #[serde(default, rename = "csrfToken")]
        csrf_token: Option<String>,
    },
    /// Subscribe to a real-time topic; server responds with `sub_ack` and an initial `snapshot`.
    Sub {
        /// Client-generated correlation ID echoed in `ServerFrame::SubAck`.
        id: String,
        /// Subscription identifier scoped to this connection.
        #[serde(rename = "subId")]
        sub_id: String,
        /// Topic name (e.g. `stats.recentRequests`, `monitoring.runtime`, `catalog.list`).
        topic: String,
        /// Optional topic filter parameters.
        #[serde(default)]
        params: Value,
    },
    /// Unsubscribe from a previously registered `subId`.
    Unsub {
        /// Optional correlation ID.
        #[serde(default)]
        id: Option<String>,
        /// Subscription identifier to remove.
        #[serde(rename = "subId")]
        sub_id: String,
    },
    /// Application-level heartbeat probe for RTT measurement and idle timeout reset.
    Ping {
        /// Client timestamp in milliseconds.
        ts: i64,
    },
}

/// Structured error payload returned in `res` or `sub_ack`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WsErrorPayload {
    /// HTTP-equivalent status code.
    pub status: u16,
    /// Machine-readable error code.
    pub code: String,
    /// Optional human-readable error details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Authenticated session summary included in the initial `hello` frame.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WsSessionInfo {
    /// Authenticated admin subject.
    pub subject: String,
    /// Optional email.
    pub email: Option<String>,
    /// Optional display name.
    pub display_name: Option<String>,
    /// Per-session CSRF token.
    pub csrf_token: String,
    /// Session expiration timestamp (RFC 3339).
    pub expires_at: String,
}

/// Push payload mode (`snapshot` replaces state; `delta` appends incremental point).
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PushMode {
    /// Complete payload snapshot.
    Snapshot,
    /// Incremental update (e.g. single new runtime sample + snapshot/channels).
    Delta,
}

/// Outbound frame sent from the gateway to the browser client.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum ServerFrame {
    /// Initial handshake frame sent immediately after WebSocket upgrade.
    Hello {
        /// Protocol version (`1`).
        #[serde(rename = "protocolVersion")]
        protocol_version: u8,
        /// Server wall-clock timestamp in milliseconds.
        #[serde(rename = "serverTime")]
        server_time: i64,
        /// Suggested client ping interval in milliseconds.
        #[serde(rename = "heartbeatIntervalMs")]
        heartbeat_interval_ms: u64,
        /// Current loaded catalog revision.
        #[serde(rename = "catalogRevision")]
        catalog_revision: i64,
        /// Active admin session metadata.
        session: WsSessionInfo,
    },
    /// Response to a `ClientFrame::Req`.
    Res {
        /// Echoed request correlation ID.
        id: String,
        /// Whether the RPC succeeded.
        ok: bool,
        /// Response payload when `ok == true`.
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
        /// Error details when `ok == false`.
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<WsErrorPayload>,
    },
    /// Acknowledgement for `ClientFrame::Sub`.
    SubAck {
        /// Echoed subscription request correlation ID.
        id: String,
        /// Subscription identifier.
        #[serde(rename = "subId")]
        sub_id: String,
        /// Whether subscription registration succeeded.
        ok: bool,
        /// Error details when `ok == false`.
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<WsErrorPayload>,
    },
    /// Real-time data push for an active subscription.
    Push {
        /// Target subscription identifier.
        #[serde(rename = "subId")]
        sub_id: String,
        /// Subscribed topic name.
        topic: String,
        /// Per-subscription monotonic sequence number.
        seq: u64,
        /// Server timestamp in milliseconds.
        ts: i64,
        /// Whether `data` is a full `snapshot` or an incremental `delta`.
        mode: PushMode,
        /// JSON payload.
        data: Value,
    },
    /// Global broadcast event not tied to a specific subscription.
    Event {
        /// Event name (`catalog.changed`, `billing.fx_updated`, `auth.revoked`).
        event: String,
        /// Event payload.
        data: Value,
    },
    /// Response to `ClientFrame::Ping`.
    Pong {
        /// Echoed client timestamp.
        ts: i64,
        /// Server timestamp in milliseconds.
        #[serde(rename = "serverTs")]
        server_ts: i64,
    },
}
