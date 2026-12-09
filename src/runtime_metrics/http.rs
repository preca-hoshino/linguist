//! Inbound HTTP telemetry middleware and byte-counting stream wrapper.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::middleware::Next;
use axum::response::Response;
use bytes::Bytes;
use futures::Stream;

use crate::state::AppState;

use super::{RouteGroup, RuntimeMetrics};

/// RAII guard decrementing inbound inflight and SSE counters when the response stream finishes/drops.
struct InboundStreamGuard {
    /// Shared runtime metrics collector.
    runtime: Arc<RuntimeMetrics>,
    /// Classified route group for this request.
    group: RouteGroup,
    /// Request arrival instant.
    started: Instant,
    /// Whether this response is an SSE stream.
    is_sse: bool,
    /// Whether completion has already been recorded.
    recorded_end: bool,
}

impl InboundStreamGuard {
    /// Decrements inflight gauges and records duration once.
    fn finish(&mut self) {
        if self.recorded_end {
            return;
        }
        self.recorded_end = true;
        self.runtime
            .counters
            .inbound_inflight
            .fetch_sub(1, Ordering::Relaxed);
        self.runtime.counters.groups[self.group as usize]
            .inflight
            .fetch_sub(1, Ordering::Relaxed);
        if self.is_sse {
            self.runtime
                .counters
                .active_sse_streams
                .fetch_sub(1, Ordering::Relaxed);
        }
        let dur_us = u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let grp = &self.runtime.counters.groups[self.group as usize];
        grp.duration_us_sum.fetch_add(dur_us, Ordering::Relaxed);
        grp.completed_count.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for InboundStreamGuard {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Zero-copy stream wrapper counting exact response bytes sent to downstream clients.
struct CountingResponseStream<S> {
    /// Wrapped Axum response byte stream.
    inner: Pin<Box<S>>,
    /// Drop guard tracking inflight and duration.
    guard: InboundStreamGuard,
}

impl<S> Stream for CountingResponseStream<S>
where
    S: Stream<Item = Result<Bytes, axum::Error>>,
{
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                let len = u64::try_from(chunk.len()).unwrap_or(0);
                self.guard
                    .runtime
                    .counters
                    .inbound_resp_bytes
                    .fetch_add(len, Ordering::Relaxed);
                self.guard.runtime.counters.groups[self.guard.group as usize]
                    .resp_bytes
                    .fetch_add(len, Ordering::Relaxed);
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(None) => {
                self.guard.finish();
                Poll::Ready(None)
            }
            other => other,
        }
    }
}

/// Axum middleware recording inbound HTTP requests, status codes, durations, and byte throughput.
pub async fn inbound_http_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let group = RouteGroup::classify(req.uri().path());
    let req_bytes = req
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let rt = Arc::clone(&state.runtime);
    rt.counters.inbound_total.fetch_add(1, Ordering::Relaxed);
    rt.counters.inbound_inflight.fetch_add(1, Ordering::Relaxed);
    rt.counters
        .inbound_req_bytes
        .fetch_add(req_bytes, Ordering::Relaxed);

    let grp = &rt.counters.groups[group as usize];
    grp.total.fetch_add(1, Ordering::Relaxed);
    grp.inflight.fetch_add(1, Ordering::Relaxed);
    grp.req_bytes.fetch_add(req_bytes, Ordering::Relaxed);

    let resp = next.run(req).await;
    let status = resp.status().as_u16();
    let is_upgrade = status == axum::http::StatusCode::SWITCHING_PROTOCOLS.as_u16();
    let is_sse = resp.status().is_success()
        && resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

    if is_upgrade || (200..300).contains(&status) {
        rt.counters.inbound_2xx.fetch_add(1, Ordering::Relaxed);
        grp.s2xx.fetch_add(1, Ordering::Relaxed);
    } else if (300..400).contains(&status) {
        rt.counters.inbound_3xx.fetch_add(1, Ordering::Relaxed);
    } else if (400..500).contains(&status) {
        rt.counters.inbound_4xx.fetch_add(1, Ordering::Relaxed);
        grp.s4xx.fetch_add(1, Ordering::Relaxed);
    } else {
        rt.counters.inbound_5xx.fetch_add(1, Ordering::Relaxed);
        grp.s5xx.fetch_add(1, Ordering::Relaxed);
    }

    if is_upgrade {
        // Preserve Hyper's upgrade extension untouched for WebSocket handshakes and end HTTP timing now.
        let mut guard = InboundStreamGuard {
            runtime: rt,
            group,
            started,
            is_sse: false,
            recorded_end: false,
        };
        guard.finish();
        return resp;
    }

    if is_sse {
        rt.counters
            .active_sse_streams
            .fetch_add(1, Ordering::Relaxed);
    }

    let guard = InboundStreamGuard {
        runtime: rt,
        group,
        started,
        is_sse,
        recorded_end: false,
    };

    let (parts, body) = resp.into_parts();
    let wrapped = Body::from_stream(CountingResponseStream {
        inner: Box::pin(body.into_data_stream()),
        guard,
    });
    Response::from_parts(parts, wrapped)
}
