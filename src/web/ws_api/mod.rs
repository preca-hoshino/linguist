//! Authenticated multiplexed WebSocket endpoint (`/api/v1/ws`) for real-time telemetry,
//! catalog synchronization, and low-latency RPC operations.

mod dispatcher;
mod protocol;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::Utc;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::auth::session::AdminSession;
use crate::realtime::RealtimeSignal;
use crate::state::AppState;
use crate::web::api_error::ApiError;
use crate::web::ws_api::dispatcher::{
    dispatch_rpc, evaluate_topic_push, to_ws_error, validate_subscription,
};
use crate::web::ws_api::protocol::{
    ClientFrame, PROTOCOL_VERSION, PushMode, ServerFrame, WsErrorPayload, WsSessionInfo,
};

/// Registers `GET /api/v1/ws` under the admin-protected router.
pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/ws", get(ws_upgrade_handler))
}

/// Active subscription state scoped to a single WebSocket connection.
#[derive(Debug)]
struct SubscriptionEntry {
    /// Subscribed topic name.
    topic: String,
    /// Topic filter parameters.
    params: Value,
    /// Monotonic sequence counter for pushed frames.
    seq: u64,
    /// Whether a matching `RealtimeSignal` arrived since the last push.
    dirty: bool,
    /// Whether an async evaluation is currently inflight for this subscription.
    inflight: bool,
    /// Timestamp of the last completed push.
    last_pushed: Option<Instant>,
    /// Minimum interval between consecutive pushes for this topic.
    min_interval: Duration,
}

/// Internal result emitted by spawned subscription evaluation tasks.
struct EvaluatedPush {
    /// Target subscription identifier.
    sub_id: String,
    /// Evaluated topic name.
    topic: String,
    /// Next sequence number.
    seq: u64,
    /// Push payload mode (`snapshot` or `delta`).
    mode: PushMode,
    /// Serialized JSON payload.
    data: Value,
}

/// RAII guard decrementing `active_ws_connections` and `RealtimeHub` slot count on disconnect.
struct WsConnectionGuard {
    /// Shared application state.
    state: AppState,
}

impl Drop for WsConnectionGuard {
    fn drop(&mut self) {
        self.state
            .runtime
            .counters
            .active_ws_connections
            .fetch_sub(1, Ordering::Relaxed);
        self.state.realtime.leave_connection();
    }
}

/// Upgrades an authenticated admin request to `/api/v1/ws` after `Origin` and capacity checks.
async fn ws_upgrade_handler(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if !validate_ws_origin(&state, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "origin_mismatch").into_response();
    }

    if Utc::now() >= session.expires_at {
        return ApiError::new(StatusCode::UNAUTHORIZED, "session_expired").into_response();
    }

    if !state
        .realtime
        .try_enter_connection(state.config.ws.max_connections)
    {
        return ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "ws_connection_limit")
            .into_response();
    }

    let max_msg = state.config.ws.max_message_bytes.max(1024);
    let state_for_socket = state.clone();
    ws.max_message_size(max_msg)
        .max_frame_size(max_msg)
        .on_upgrade(move |socket| handle_socket(socket, state_for_socket, session))
}

/// Validates the browser `Origin` header against `Host`/`X-Forwarded-Host` and `oidc.redirect_uri`.
fn validate_ws_origin(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(origin_raw) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // Non-browser clients (e.g. integration tests) may omit Origin; cookie session still applies.
        return true;
    };
    let Ok(origin_url) = reqwest::Url::parse(origin_raw) else {
        return false;
    };
    let Some(origin_host) = origin_url.host_str() else {
        return false;
    };
    let origin_port = origin_url.port_or_known_default();

    let host_header = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.split(',').next())
        .map(str::trim);

    if let Some(host_val) = host_header
        && !host_val.is_empty()
        && let Ok(host_url) = reqwest::Url::parse(&format!("{}://{host_val}", origin_url.scheme()))
        && host_url.host_str() == Some(origin_host)
        && host_url.port_or_known_default() == origin_port
    {
        return true;
    }

    if let Some(oidc) = &state.oidc
        && let Ok(redirect_url) = reqwest::Url::parse(&oidc.config().redirect_uri)
        && redirect_url.scheme() == origin_url.scheme()
        && redirect_url.host_str() == Some(origin_host)
        && redirect_url.port_or_known_default() == origin_port
    {
        return true;
    }

    false
}

/// Main per-connection lifecycle handling RPCs, subscriptions, heartbeats, and shutdown.
#[allow(clippy::too_many_lines)]
async fn handle_socket(socket: WebSocket, state: AppState, session: AdminSession) {
    state
        .runtime
        .counters
        .active_ws_connections
        .fetch_add(1, Ordering::Relaxed);
    let _conn_guard = WsConnectionGuard {
        state: state.clone(),
    };

    let (mut ws_sink, mut ws_stream) = socket.split();
    let queue_cap = state.config.ws.outbound_queue_size.max(16);
    let (out_tx, mut out_rx) = mpsc::channel::<ServerFrame>(queue_cap);
    let (close_tx, mut close_rx) = mpsc::channel::<CloseFrame>(2);

    let writer_state = state.clone();
    let writer_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                Some(close) = close_rx.recv() => {
                    let _ = ws_sink.send(Message::Close(Some(close))).await;
                    break;
                }
                maybe_frame = out_rx.recv() => {
                    let Some(frame) = maybe_frame else {
                        break;
                    };
                    let Ok(text) = serde_json::to_string(&frame) else {
                        continue;
                    };
                    let len = u64::try_from(text.len()).unwrap_or(0);
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                    writer_state.runtime.counters.ws_messages_out.fetch_add(1, Ordering::Relaxed);
                    writer_state.runtime.counters.ws_bytes_out.fetch_add(len, Ordering::Relaxed);
                }
            }
        }
    });

    // Send initial `hello` frame.
    let hello = ServerFrame::Hello {
        protocol_version: PROTOCOL_VERSION,
        server_time: Utc::now().timestamp_millis(),
        heartbeat_interval_ms: state.config.ws.heartbeat_interval_secs.max(5) * 1000,
        catalog_revision: state.catalog.load().revision(),
        session: WsSessionInfo {
            subject: session.subject.clone(),
            email: session.email.clone(),
            display_name: session.display_name.clone(),
            csrf_token: session.csrf_token.clone(),
            expires_at: session.expires_at.to_rfc3339(),
        },
    };
    if out_tx.send(hello).await.is_err() {
        let _ = writer_task.await;
        return;
    }

    let mut subs: HashMap<String, SubscriptionEntry> = HashMap::new();
    let (push_res_tx, mut push_res_rx) = mpsc::channel::<EvaluatedPush>(64);
    let mut signal_rx = state.realtime.subscribe();
    let mut shutdown_rx = state.realtime.subscribe_shutdown();

    let mut throttle_tick = tokio::time::interval(Duration::from_millis(250));
    throttle_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut session_tick = tokio::time::interval(Duration::from_secs(15));
    session_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let idle_timeout = Duration::from_secs(state.config.ws.idle_timeout_secs.max(15));
    let mut last_activity = Instant::now();

    loop {
        tokio::select! {
            biased;

            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    let _ = close_tx.try_send(CloseFrame {
                        code: 1001,
                        reason: "server shutting down".into(),
                    });
                    break;
                }
            }

            maybe_msg = ws_stream.next() => {
                match maybe_msg {
                    Some(Ok(Message::Text(text))) => {
                        last_activity = Instant::now();
                        let len = u64::try_from(text.len()).unwrap_or(0);
                        state.runtime.counters.ws_messages_in.fetch_add(1, Ordering::Relaxed);
                        state.runtime.counters.ws_bytes_in.fetch_add(len, Ordering::Relaxed);
                        handle_client_text(
                            &state,
                            &session,
                            &text,
                            &out_tx,
                            &mut subs,
                            &push_res_tx,
                        );
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_activity = Instant::now();
                        let _ = payload;
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_activity = Instant::now();
                    }
                    Some(Ok(Message::Binary(_))) => {
                        last_activity = Instant::now();
                        let _ = out_tx.try_send(ServerFrame::Event {
                            event: "ws.error".to_string(),
                            data: json!({ "code": "binary_unsupported" }),
                        });
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(err)) => {
                        debug!(error = %err, "WebSocket stream read error");
                        break;
                    }
                }
            }

            Some(evaluated) = push_res_rx.recv() => {
                if let Some(entry) = subs.get_mut(&evaluated.sub_id) {
                    entry.inflight = false;
                    entry.last_pushed = Some(Instant::now());
                    entry.seq = evaluated.seq;
                    let frame = ServerFrame::Push {
                        sub_id: evaluated.sub_id,
                        topic: evaluated.topic,
                        seq: evaluated.seq,
                        ts: Utc::now().timestamp_millis(),
                        mode: evaluated.mode,
                        data: evaluated.data,
                    };
                    if out_tx.try_send(frame).is_err() {
                        // Drop stale push under backpressure; next signal will re-mark dirty.
                        entry.dirty = true;
                    }
                }
            }

            signal_res = signal_rx.recv() => {
                match signal_res {
                    Ok(RealtimeSignal::SessionRevoked { session_id }) => {
                        if session_id == session.session_id {
                            let _ = out_tx.try_send(ServerFrame::Event {
                                event: "auth.revoked".to_string(),
                                data: json!({ "reason": "logout" }),
                            });
                            let _ = close_tx.try_send(CloseFrame {
                                code: 4401,
                                reason: "session revoked".into(),
                            });
                            break;
                        }
                    }
                    Ok(signal) => {
                        let lifecycle = match &signal {
                            RealtimeSignal::RequestLifecycle { item } =>
                                Some(("stats.requestLifecycle", json!({ "item": item }))),
                            RealtimeSignal::McpRequestLifecycle { item } =>
                                Some(("stats.mcpRequestLifecycle", json!({ "item": item }))),
                            _ => None,
                        };
                        if let Some((topic, data)) = lifecycle {
                            for (sub_id, entry) in &mut subs {
                                if entry.topic == topic {
                                    // Avoid letting an in-flight snapshot overwrite a newer event.
                                    if entry.inflight {
                                        entry.dirty = true;
                                    } else {
                                        entry.seq = entry.seq.saturating_add(1);
                                        let frame = ServerFrame::Push {
                                            sub_id: sub_id.clone(), topic: entry.topic.clone(),
                                            seq: entry.seq, ts: Utc::now().timestamp_millis(),
                                            mode: PushMode::Delta, data: data.clone(),
                                        };
                                        if out_tx.try_send(frame).is_err() { entry.dirty = true; }
                                    }
                                }
                            }
                        }
                        forward_global_event(&signal, &out_tx);
                        mark_dirty_and_trigger(&state, &signal, &mut subs, &push_res_tx);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "WebSocket broadcast receiver lagged; marking subscriptions dirty");
                        for entry in subs.values_mut() {
                            entry.dirty = true;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }

            _ = throttle_tick.tick() => {
                flush_dirty_subscriptions(&state, &mut subs, &push_res_tx);
            }

            _ = session_tick.tick() => {
                if Utc::now() >= session.expires_at {
                    let _ = out_tx.try_send(ServerFrame::Event {
                        event: "auth.revoked".to_string(),
                        data: json!({ "reason": "expired" }),
                    });
                    let _ = close_tx.try_send(CloseFrame {
                        code: 4401,
                        reason: "session expired".into(),
                    });
                    break;
                }
                if last_activity.elapsed() > idle_timeout {
                    let _ = close_tx.try_send(CloseFrame {
                        code: 1000,
                        reason: "idle timeout".into(),
                    });
                    break;
                }
            }
        }
    }

    drop(out_tx);
    drop(close_tx);
    let _ = writer_task.await;
}

/// Parses an inbound JSON text frame and dispatches RPC, subscription, or ping handling.
fn handle_client_text(
    state: &AppState,
    session: &AdminSession,
    text: &str,
    out_tx: &mpsc::Sender<ServerFrame>,
    subs: &mut HashMap<String, SubscriptionEntry>,
    push_res_tx: &mpsc::Sender<EvaluatedPush>,
) {
    let frame = match serde_json::from_str::<ClientFrame>(text) {
        Ok(f) => f,
        Err(err) => {
            let _ = out_tx.try_send(ServerFrame::Event {
                event: "ws.error".to_string(),
                data: json!({ "code": "invalid_frame", "message": err.to_string() }),
            });
            return;
        }
    };

    match frame {
        ClientFrame::Ping { ts } => {
            let _ = out_tx.try_send(ServerFrame::Pong {
                ts,
                server_ts: Utc::now().timestamp_millis(),
            });
        }
        ClientFrame::Req {
            id,
            method,
            params,
            csrf_token,
        } => {
            let state_c = state.clone();
            let session_c = session.clone();
            let out_c = out_tx.clone();
            tokio::spawn(async move {
                let frame = match dispatch_rpc(
                    &state_c,
                    &session_c,
                    &method,
                    params,
                    csrf_token.as_deref(),
                )
                .await
                {
                    Ok(data) => ServerFrame::Res {
                        id,
                        ok: true,
                        data: Some(data),
                        error: None,
                    },
                    Err(err) => ServerFrame::Res {
                        id,
                        ok: false,
                        data: None,
                        error: Some(to_ws_error(err)),
                    },
                };
                let _ = out_c.send(frame).await;
            });
        }
        ClientFrame::Sub {
            id,
            sub_id,
            topic,
            params,
        } => {
            handle_subscribe(state, id, sub_id, topic, params, out_tx, subs, push_res_tx);
        }
        ClientFrame::Unsub { id, sub_id } => {
            subs.remove(&sub_id);
            if let Some(req_id) = id {
                let _ = out_tx.try_send(ServerFrame::Res {
                    id: req_id,
                    ok: true,
                    data: Some(json!({ "unsubscribed": sub_id })),
                    error: None,
                });
            }
        }
    }
}

/// Validates and registers a topic subscription and triggers an immediate initial snapshot push.
#[allow(clippy::too_many_arguments)]
fn handle_subscribe(
    state: &AppState,
    id: String,
    sub_id: String,
    topic: String,
    params: Value,
    out_tx: &mpsc::Sender<ServerFrame>,
    subs: &mut HashMap<String, SubscriptionEntry>,
    push_res_tx: &mpsc::Sender<EvaluatedPush>,
) {
    let max_subs = state.config.ws.max_subscriptions_per_conn.max(1);
    if !subs.contains_key(&sub_id) && subs.len() >= max_subs {
        let _ = out_tx.try_send(ServerFrame::SubAck {
            id,
            sub_id,
            ok: false,
            error: Some(WsErrorPayload {
                status: 429,
                code: "too_many_subscriptions".to_string(),
                message: Some(format!("maximum {max_subs} active subscriptions reached")),
            }),
        });
        return;
    }

    if let Err(err) = validate_subscription(&topic, &params) {
        let _ = out_tx.try_send(ServerFrame::SubAck {
            id,
            sub_id,
            ok: false,
            error: Some(to_ws_error(err)),
        });
        return;
    }

    let min_interval = topic_min_interval(state, &topic);
    let entry = SubscriptionEntry {
        topic: topic.clone(),
        params: params.clone(),
        seq: 0,
        dirty: false,
        inflight: true,
        last_pushed: None,
        min_interval,
    };
    subs.insert(sub_id.clone(), entry);

    let _ = out_tx.try_send(ServerFrame::SubAck {
        id,
        sub_id: sub_id.clone(),
        ok: true,
        error: None,
    });

    spawn_topic_eval(state, sub_id, topic, params, 1, true, push_res_tx);
}

/// Emits non-subscription global notification events (`catalog.changed`, `billing.fx_updated`).
fn forward_global_event(signal: &RealtimeSignal, out_tx: &mpsc::Sender<ServerFrame>) {
    match signal {
        RealtimeSignal::CatalogChanged { revision } => {
            let _ = out_tx.try_send(ServerFrame::Event {
                event: "catalog.changed".to_string(),
                data: json!({ "revision": revision }),
            });
        }
        RealtimeSignal::BillingFxUpdated => {
            let _ = out_tx.try_send(ServerFrame::Event {
                event: "billing.fx_updated".to_string(),
                data: json!({}),
            });
        }
        RealtimeSignal::LogsPersisted { .. }
        | RealtimeSignal::McpLogsPersisted { .. }
        | RealtimeSignal::ScriptLogsChanged
        | RealtimeSignal::RequestLifecycle { .. }
        | RealtimeSignal::McpRequestLifecycle { .. }
        | RealtimeSignal::RuntimeSampled
        | RealtimeSignal::SessionRevoked { .. } => {}
    }
}

/// Marks matching subscriptions dirty upon signal arrival and immediately flushes zero-delay topics.
fn mark_dirty_and_trigger(
    state: &AppState,
    signal: &RealtimeSignal,
    subs: &mut HashMap<String, SubscriptionEntry>,
    push_res_tx: &mpsc::Sender<EvaluatedPush>,
) {
    let mut has_immediate = false;
    for entry in subs.values_mut() {
        if topic_matches_signal(&entry.topic, signal) {
            entry.dirty = true;
            if entry.min_interval.is_zero() {
                has_immediate = true;
            }
        }
    }
    if has_immediate {
        flush_dirty_subscriptions(state, subs, push_res_tx);
    }
}

/// Flushes dirty subscriptions whose throttle window has elapsed.
fn flush_dirty_subscriptions(
    state: &AppState,
    subs: &mut HashMap<String, SubscriptionEntry>,
    push_res_tx: &mpsc::Sender<EvaluatedPush>,
) {
    let now = Instant::now();
    for (sub_id, entry) in subs.iter_mut() {
        if !entry.dirty || entry.inflight {
            continue;
        }
        let ready = entry
            .last_pushed
            .is_none_or(|prev| now.duration_since(prev) >= entry.min_interval);
        if !ready {
            continue;
        }
        entry.dirty = false;
        entry.inflight = true;
        let next_seq = entry.seq.saturating_add(1);
        spawn_topic_eval(
            state,
            sub_id.clone(),
            entry.topic.clone(),
            entry.params.clone(),
            next_seq,
            false,
            push_res_tx,
        );
    }
}

/// Spawns an asynchronous topic evaluation task and forwards its result to the connection loop.
fn spawn_topic_eval(
    state: &AppState,
    sub_id: String,
    topic: String,
    params: Value,
    seq: u64,
    is_initial: bool,
    push_res_tx: &mpsc::Sender<EvaluatedPush>,
) {
    let state_c = state.clone();
    let tx_c = push_res_tx.clone();
    tokio::spawn(async move {
        match evaluate_topic_push(&state_c, &topic, &params, is_initial).await {
            Ok((mode, data)) => {
                let _ = tx_c
                    .send(EvaluatedPush {
                        sub_id,
                        topic,
                        seq,
                        mode,
                        data,
                    })
                    .await;
            }
            Err(err) => {
                debug!(%topic, error = %err.code, "topic push evaluation failed");
            }
        }
    });
}

/// Returns the minimum push interval for a given subscription topic.
fn topic_min_interval(state: &AppState, topic: &str) -> Duration {
    match topic {
        "monitoring.runtime"
        | "stats.requestLifecycle"
        | "stats.mcpRequestLifecycle"
        | "catalog.status"
        | "catalog.list"
        | "catalog.detail" => Duration::ZERO,
        "stats.recentRequests" | "stats.scriptLogLifecycle" => {
            Duration::from_millis(state.config.ws.logs_push_min_interval_ms.max(500))
        }
        _ => Duration::from_millis(state.config.ws.stats_push_min_interval_ms),
    }
}

/// Checks whether a subscription topic should refresh when `signal` occurs.
fn topic_matches_signal(topic: &str, signal: &RealtimeSignal) -> bool {
    match signal {
        RealtimeSignal::LogsPersisted { .. } => matches!(
            topic,
            "stats.overview"
                | "stats.leaderboard"
                | "stats.dailyModels"
                | "stats.recentRequests"
                | "monitoring.traffic"
                | "monitoring.performance"
                | "monitoring.routing"
                | "monitoring.errors"
                | "monitoring.cost"
                | "billing.dashboard"
        ),
        RealtimeSignal::McpLogsPersisted { .. } => matches!(
            topic,
            "stats.overview"
                | "stats.mcpRecentRequests"
                | "monitoring.core.usage"
                | "monitoring.core.cost"
                | "monitoring.core.errors"
                | "monitoring.mcp.usage"
                | "monitoring.mcp.performance"
                | "monitoring.mcp.forwarding"
                | "monitoring.mcp.errors"
                | "monitoring.mcp.cost"
        ),
        RealtimeSignal::ScriptLogsChanged => {
            matches!(topic, "stats.scriptLogLifecycle" | "monitoring.scripts")
        }
        RealtimeSignal::RequestLifecycle { .. }
        | RealtimeSignal::McpRequestLifecycle { .. }
        | RealtimeSignal::SessionRevoked { .. } => false,
        RealtimeSignal::RuntimeSampled => topic == "monitoring.runtime",
        RealtimeSignal::CatalogChanged { .. } => matches!(
            topic,
            "catalog.status"
                | "catalog.list"
                | "catalog.detail"
                | "stats.overview"
                | "stats.leaderboard"
                | "stats.recentRequests"
                | "monitoring.traffic"
                | "monitoring.performance"
                | "monitoring.routing"
                | "monitoring.errors"
                | "monitoring.cost"
                | "monitoring.scripts"
        ),
        RealtimeSignal::BillingFxUpdated => matches!(
            topic,
            "billing.dashboard" | "monitoring.cost" | "stats.recentRequests"
        ),
    }
}
