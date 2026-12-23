//! SSE stream adapter and exactly-once telemetry completion.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::Bytes;
use futures::Stream;

use crate::metrics_cache::{MetricSample, MetricsCache};
use crate::models::RequestLogRecord;

use super::{InspectionMetadata, SseCompletedFlag, StreamTelemetryTracker};

/// Callback signature executed when a stream completes or drops early.
pub type CompletionCallback = Arc<dyn Fn(RequestLogRecord) + Send + Sync>;

/// `futures::Stream` wrapper transparently inspecting SSE byte chunks without buffering
/// the entire stream, finalizing telemetry and updating `MetricsCache` on completion/drop.
pub struct InspectedByteStream<S> {
    /// Upstream byte stream.
    inner: Pin<Box<S>>,
    /// Telemetry tracker.
    tracker: Arc<Mutex<StreamTelemetryTracker>>,
    /// Shared flag flipped when `[DONE]` or a terminal `finish_reason` is observed.
    completed_flag: SseCompletedFlag,
    /// Live metrics cache updated on completion.
    metrics_cache: MetricsCache,
    /// Callback invoked once with the finalized `RequestLogRecord`.
    on_complete: CompletionCallback,
    /// Emits trailing buffered line once when upstream stream ends.
    tail_flushed: bool,
}

impl<S> std::fmt::Debug for InspectedByteStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InspectedByteStream")
            .finish_non_exhaustive()
    }
}

impl<S> InspectedByteStream<S> {
    /// Wraps an upstream byte stream with zero-delay SSE telemetry inspection.
    #[must_use]
    pub fn new(
        inner: S,
        meta: InspectionMetadata,
        metrics_cache: MetricsCache,
        on_complete: CompletionCallback,
    ) -> Self {
        let completed_flag = SseCompletedFlag::new();
        Self {
            inner: Box::pin(inner),
            tracker: Arc::new(Mutex::new(
                StreamTelemetryTracker::new(meta).with_completed_flag(completed_flag.clone()),
            )),
            completed_flag,
            metrics_cache,
            on_complete,
            tail_flushed: false,
        }
    }

    /// Returns the shared completion flag for response-body finalization.
    #[must_use]
    pub(in crate::proxy) fn completed_flag(&self) -> SseCompletedFlag {
        self.completed_flag.clone()
    }

    /// Finalizes and dispatches telemetry once.
    fn emit_final(&self, error_message: Option<String>, client_disconnect: bool) {
        let Ok(mut guard) = self.tracker.lock() else {
            return;
        };
        let pid = guard.meta.provider_id.clone();
        let mid = guard.meta.model_id.clone();
        let status = guard.meta.status_code;
        let finalized = if client_disconnect {
            if guard.is_logically_complete() {
                guard.finalize(None, None)
            } else {
                guard.finalize_client_disconnect(
                    error_message.unwrap_or_else(|| "client closed SSE stream early".to_string()),
                )
            }
        } else {
            guard.finalize(error_message, None)
        };
        if let Some((metrics, record)) = finalized {
            if let Some(rt) = &guard.meta.runtime_metrics
                && record.upstream_outcome.as_deref() == Some("stream_error")
            {
                rt.counters
                    .outbound_sse_interrupted
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            self.metrics_cache.record(
                &pid,
                &mid,
                MetricSample {
                    timestamp: record.created_at,
                    decode_tps: metrics.decode_tps,
                    ttft_ms: metrics.ttft_ms,
                    total_duration_ms: metrics.total_duration_ms,
                    is_error: status >= 400,
                },
            );
            (self.on_complete)(record);
        }
    }
}

impl<S, E> Stream for InspectedByteStream<S>
where
    S: Stream<Item = Result<Bytes, E>>,
    E: std::error::Error + Send + Sync + 'static,
{
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.tail_flushed {
            return Poll::Ready(None);
        }

        match self.inner.as_mut().poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(chunk))) => {
                let out = if let Ok(mut guard) = self.tracker.lock() {
                    if let Some(rt) = &guard.meta.runtime_metrics {
                        rt.counters.outbound_resp_bytes.fetch_add(
                            u64::try_from(chunk.len()).unwrap_or(0),
                            std::sync::atomic::Ordering::Relaxed,
                        );
                    }
                    guard.process_sse_bytes(chunk)
                } else {
                    chunk
                };
                Poll::Ready(Some(Ok(out)))
            }
            Poll::Ready(Some(Err(err))) => {
                let msg = format!("upstream stream interrupted: {:#}", anyhow::Error::new(err));
                self.emit_final(Some(msg.clone()), false);
                self.tail_flushed = true;
                Poll::Ready(Some(Err(std::io::Error::other(msg))))
            }
            Poll::Ready(None) => {
                let tail = if let Ok(mut guard) = self.tracker.lock() {
                    guard.finish_sse_tail()
                } else {
                    Bytes::new()
                };
                self.emit_final(None, false);
                self.tail_flushed = true;
                if tail.is_empty() {
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Ok(tail)))
                }
            }
        }
    }
}

impl<S> Drop for InspectedByteStream<S> {
    fn drop(&mut self) {
        // Ensure telemetry is recorded even if the downstream client closes before EOF.
        self.emit_final(Some("client closed SSE stream early".to_string()), true);
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::super::tests::test_meta;
    use super::*;
    use crate::config::MetricsConfig;

    #[tokio::test]
    #[allow(clippy::assert_is_empty, clippy::unwrap_used)]
    async fn clean_eof_yields_rewritten_tail_and_finalizes_once() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        // The final line has no delimiter, so token detection and model rewriting happen at EOF.
        let input = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(
            br#"data: {"model":"upstream","choices":[{"delta":{"content":"hi"}}]}"#,
        ))]);
        let mut stream = InspectedByteStream::new(
            input,
            test_meta(true, true),
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        assert!(stream.next().await.unwrap().unwrap().is_empty());
        assert!(recorded.lock().unwrap().is_empty());
        assert_eq!(
            stream.next().await.unwrap().unwrap().as_ref(),
            br#"data: {"model":"smart-coder","choices":[{"delta":{"content":"hi"}}]}"#
        );
        assert!(stream.next().await.is_none());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(!records[0].interrupted);
        assert!(records[0].error_message.is_none());
        assert_eq!(records[0].first_token_observed, Some(true));
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn interrupted_sse_records_the_underlying_error_once() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        let error = std::io::Error::other(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "upstream read timed out",
        ));
        let input = futures::stream::iter([Err::<Bytes, _>(error)]);
        let mut stream = InspectedByteStream::new(
            input,
            test_meta(true, false),
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        assert!(stream.next().await.unwrap().is_err());
        assert!(stream.next().await.is_none());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(
            records[0]
                .error_message
                .as_deref()
                .unwrap()
                .contains("upstream read timed out")
        );
        assert_eq!(records[0].upstream_outcome.as_deref(), Some("stream_error"));
        assert_eq!(records[0].downstream_status_code, Some(502));
        assert_eq!(records[0].downstream_outcome.as_deref(), Some("error"));
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn drop_after_done_records_completed_delivery() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        let runtime = Arc::new(crate::runtime_metrics::RuntimeMetrics::new());
        let mut meta = test_meta(true, false);
        meta.runtime_metrics = Some(Arc::clone(&runtime));
        // Upstream emits [DONE] and then stalls open (Pending forever).
        let input = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n",
        ))])
        .chain(futures::stream::pending());
        let mut stream = InspectedByteStream::new(
            input,
            meta,
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        let flag = stream.completed_flag();
        let _ = stream.next().await.unwrap().unwrap();
        assert!(flag.is_completed());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(!records[0].interrupted);
        assert!(records[0].error_message.is_none());
        assert_eq!(records[0].upstream_outcome.as_deref(), Some("success"));
        assert_eq!(records[0].downstream_status_code, Some(200));
        assert_eq!(records[0].downstream_outcome.as_deref(), Some("delivered"));
        assert_eq!(
            runtime
                .counters
                .outbound_sse_interrupted
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn drop_after_finish_reason_records_completed_delivery() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        let input = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(
            b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\n",
        ))])
        .chain(futures::stream::pending());
        let mut stream = InspectedByteStream::new(
            input,
            test_meta(true, true),
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        let flag = stream.completed_flag();
        let _ = stream.next().await.unwrap().unwrap();
        assert!(flag.is_completed());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(!records[0].interrupted);
        assert!(records[0].error_message.is_none());
        assert_eq!(records[0].upstream_outcome.as_deref(), Some("success"));
        assert_eq!(records[0].downstream_status_code, Some(200));
        assert_eq!(records[0].downstream_outcome.as_deref(), Some("delivered"));
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn drop_mid_stream_records_client_disconnected_without_502() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        let runtime = Arc::new(crate::runtime_metrics::RuntimeMetrics::new());
        let mut meta = test_meta(true, false);
        meta.runtime_metrics = Some(Arc::clone(&runtime));
        let input = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
        ))])
        .chain(futures::stream::pending());
        let mut stream = InspectedByteStream::new(
            input,
            meta,
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        let flag = stream.completed_flag();
        let _ = stream.next().await.unwrap().unwrap();
        assert!(!flag.is_completed());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].interrupted);
        assert_eq!(
            records[0].error_message.as_deref(),
            Some("client closed SSE stream early")
        );
        assert_eq!(
            records[0].upstream_outcome.as_deref(),
            Some("client_disconnected")
        );
        assert_eq!(records[0].downstream_status_code, Some(200));
        assert_eq!(
            records[0].downstream_outcome.as_deref(),
            Some("disconnected")
        );
        assert_eq!(
            runtime
                .counters
                .outbound_sse_interrupted
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }
}
