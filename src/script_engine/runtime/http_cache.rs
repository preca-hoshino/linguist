//! TTL and singleflight cache structures shared by script HTTP invocations.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// Cached HTTP response entry for `linguist.http` TTL cache.
#[derive(Debug, Clone)]
pub(super) struct CachedHttpEntry {
    /// Expiration instant.
    expires_at: Instant,
    /// Cached JSON payload `{ status, body }`.
    payload: String,
}

/// Receiver subscribed to an in-flight HTTP request.
pub(super) type InflightReceiver = watch::Receiver<Option<Result<String, String>>>;
/// One registered in-flight fetch.
#[derive(Debug, Clone)]
struct InflightEntry {
    /// Unique id guarding against a stale leader removing a replacement entry.
    id: u64,
    /// Receiver shared with coalesced requests.
    receiver: InflightReceiver,
}

/// Map of in-flight HTTP requests keyed by cache key.
type InflightHttpMap = Mutex<HashMap<String, InflightEntry>>;
/// Unique IDs assigned to singleflight leaders.
static NEXT_INFLIGHT_ID: AtomicU64 = AtomicU64::new(1);

/// Request role selected by the singleflight registry.
#[derive(Debug)]
pub(super) enum InflightRequest {
    /// A compatible request is already in progress.
    Follower(InflightReceiver),
    /// This request owns the fetch and will publish its result.
    Leader(InflightLeader),
}

/// RAII guard that removes a leader's in-flight key when it finishes or is cancelled.
#[derive(Debug)]
pub(super) struct InflightLeader {
    /// Cache containing the in-flight request.
    cache: Arc<HttpCache>,
    /// Cache key reserved by this request.
    key: String,
    /// Unique ID of this reservation.
    id: u64,
    /// Broadcast sender retained until completion or cancellation.
    sender: Option<watch::Sender<Option<Result<String, String>>>>,
}

impl InflightLeader {
    /// Publishes a result and releases the key before another request can join it.
    pub(super) fn finish(mut self, result: Result<String, String>) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Some(result));
        }
    }

    /// Removes this request's in-flight key if it is still registered.
    fn remove_key(&self) {
        if let Ok(mut inflight) = self.cache.inflight.lock()
            && inflight
                .get(&self.key)
                .is_some_and(|entry| entry.id == self.id)
        {
            inflight.remove(&self.key);
        }
    }
}

impl Drop for InflightLeader {
    fn drop(&mut self) {
        self.remove_key();
    }
}

/// Thread-safe Singleflight + TTL memory cache for `linguist.http`.
#[derive(Debug, Default)]
pub(super) struct HttpCache {
    /// Completed cached entries keyed by `cacheKey`.
    pub(super) entries: Mutex<HashMap<String, CachedHttpEntry>>,
    /// Active in-flight fetches keyed by `cacheKey`.
    inflight: InflightHttpMap,
}

impl HttpCache {
    /// Looks up a non-expired cached entry.
    pub(super) fn get(&self, key: &str) -> Option<String> {
        let mut guard = self.entries.lock().ok()?;
        let entry = guard.get(key)?;
        if Instant::now() < entry.expires_at {
            return Some(entry.payload.clone());
        }
        guard.remove(key);
        None
    }

    /// Inserts a cached entry with `ttl_secs`.
    pub(super) fn insert(&self, key: String, payload: String, ttl_secs: u64) {
        if ttl_secs == 0 {
            return;
        }
        if let Ok(mut guard) = self.entries.lock() {
            if guard.len() > 4096 {
                let now = Instant::now();
                guard.retain(|_, v| v.expires_at > now);
            }
            guard.insert(
                key,
                CachedHttpEntry {
                    expires_at: Instant::now() + Duration::from_secs(ttl_secs),
                    payload,
                },
            );
        }
    }

    /// Joins an existing fetch or registers a leader with cancellation cleanup.
    pub(super) fn begin_or_join(self: &Arc<Self>, key: String) -> Option<InflightRequest> {
        let mut inflight = self.inflight.lock().ok()?;
        if let Some(entry) = inflight.get(&key) {
            return Some(InflightRequest::Follower(entry.receiver.clone()));
        }
        let id = NEXT_INFLIGHT_ID.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = watch::channel(None);
        inflight.insert(key.clone(), InflightEntry { id, receiver });
        Some(InflightRequest::Leader(InflightLeader {
            cache: Arc::clone(self),
            key,
            id,
            sender: Some(sender),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{HttpCache, InflightRequest};
    use std::sync::Arc;

    #[test]
    fn cancelled_inflight_leader_removes_its_key() {
        let cache = Arc::new(HttpCache::default());
        let leader = cache.begin_or_join("key".to_string());
        assert!(matches!(leader, Some(InflightRequest::Leader(_))));
        drop(leader);
        assert!(matches!(
            cache.begin_or_join("key".to_string()),
            Some(InflightRequest::Leader(_))
        ));
    }

    #[tokio::test]
    async fn leader_completion_notifies_followers_and_releases_key() {
        let cache = Arc::new(HttpCache::default());
        let leader = cache.begin_or_join("key".to_string());
        assert!(matches!(leader, Some(InflightRequest::Leader(_))));
        let Some(InflightRequest::Leader(leader)) = leader else {
            return;
        };
        let follower = cache.begin_or_join("key".to_string());
        assert!(matches!(follower, Some(InflightRequest::Follower(_))));
        let Some(InflightRequest::Follower(follower)) = follower else {
            return;
        };
        leader.finish(Ok("payload".to_string()));
        assert!(
            follower.borrow().as_ref().is_some_and(|result| {
                result.as_ref().is_ok_and(|payload| payload == "payload")
            })
        );
        assert!(matches!(
            cache.begin_or_join("key".to_string()),
            Some(InflightRequest::Leader(_))
        ));
    }
}
