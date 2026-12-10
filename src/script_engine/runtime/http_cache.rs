//! TTL and singleflight cache structures shared by script HTTP invocations.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// Maximum number of completed HTTP cache entries.
const MAX_CACHE_ENTRIES: usize = 4096;
/// Approximate maximum bytes retained by completed cache keys and payloads (16 MiB).
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum bytes retained for one cache key and payload (8 MiB).
const MAX_CACHE_ENTRY_BYTES: usize = 8 * 1024 * 1024;
/// Maximum cache-key length in bytes for caller-provided and stored keys.
pub(super) const MAX_CACHE_KEY_BYTES: usize = 512;
/// Maximum number of distinct requests retained for singleflight.
const MAX_INFLIGHT_ENTRIES: usize = 256;

/// Cached HTTP response entry for `linguist.http` TTL cache.
#[derive(Debug, Clone)]
pub(super) struct CachedHttpEntry {
    /// Expiration instant.
    expires_at: Instant,
    /// Shared immutable JSON payload `{ status, body }`.
    payload: Arc<str>,
    /// Approximate key and payload size used by the cache budget.
    accounted_bytes: usize,
}

/// Shared immutable cached or in-flight response body.
type SharedPayload = Arc<str>;
/// Result shared between a singleflight leader and its followers.
type SharedFetchResult = Result<SharedPayload, String>;
/// Optional state published by a singleflight leader.
type PublishedFetchResult = Option<SharedFetchResult>;
/// Broadcast sender used by an in-flight HTTP request.
type InflightSender = watch::Sender<PublishedFetchResult>;
/// Receiver subscribed to an in-flight HTTP request.
pub(super) type InflightReceiver = watch::Receiver<PublishedFetchResult>;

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
    sender: Option<InflightSender>,
}

impl InflightLeader {
    /// Publishes a result and releases the key before another request can join it.
    pub(super) fn finish(mut self, result: Result<Arc<str>, String>) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Some(result));
        }
        self.remove_key();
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

/// Completed cache entries and their approximate retained size.
#[derive(Debug, Default)]
struct CacheState {
    /// Cached entries keyed by `cacheKey`.
    entries: HashMap<String, CachedHttpEntry>,
    /// Approximate retained bytes for keys and payloads.
    bytes: usize,
}

/// Thread-safe, bounded TTL and singleflight memory cache for `linguist.http`.
#[derive(Debug, Default)]
pub(super) struct HttpCache {
    /// Completed cache entries.
    entries: Mutex<CacheState>,
    /// Active in-flight fetches keyed by `cacheKey`.
    inflight: InflightHttpMap,
}

impl HttpCache {
    /// Looks up a non-expired cached entry.
    pub(super) fn get(&self, key: &str) -> Option<Arc<str>> {
        let mut state = self.entries.lock().ok()?;
        let expired = state
            .entries
            .get(key)
            .is_some_and(|entry| Instant::now() >= entry.expires_at);
        if expired {
            remove_entry(&mut state, key);
            return None;
        }
        state
            .entries
            .get(key)
            .map(|entry| Arc::clone(&entry.payload))
    }

    /// Inserts a response if its TTL and size fit the explicit cache budgets.
    pub(super) fn insert(&self, key: String, payload: Arc<str>, ttl_secs: u64) {
        if ttl_secs == 0 || key.len() > MAX_CACHE_KEY_BYTES {
            return;
        }
        let now = Instant::now();
        let Some(expires_at) = now.checked_add(Duration::from_secs(ttl_secs)) else {
            return;
        };
        let accounted_bytes = key.len().saturating_add(payload.len());
        if accounted_bytes > MAX_CACHE_ENTRY_BYTES || accounted_bytes > MAX_CACHE_BYTES {
            return;
        }
        let Ok(mut state) = self.entries.lock() else {
            return;
        };

        prune_expired(&mut state, now);
        remove_entry(&mut state, &key);
        while state.entries.len() >= MAX_CACHE_ENTRIES
            || state.bytes.saturating_add(accounted_bytes) > MAX_CACHE_BYTES
        {
            let Some(eviction_key) = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(entry_key, _)| entry_key.clone())
            else {
                return;
            };
            remove_entry(&mut state, &eviction_key);
        }

        state.bytes = state.bytes.saturating_add(accounted_bytes);
        state.entries.insert(
            key,
            CachedHttpEntry {
                expires_at,
                payload,
                accounted_bytes,
            },
        );
    }

    /// Returns the current number of non-expired completed cache entries.
    pub(super) fn entry_count(&self) -> usize {
        let Ok(mut state) = self.entries.lock() else {
            return 0;
        };
        prune_expired(&mut state, Instant::now());
        state.entries.len()
    }

    /// Returns the approximate retained bytes counted against the completed-entry budget.
    #[cfg(test)]
    fn entry_bytes(&self) -> usize {
        self.entries.lock().map_or(0, |state| state.bytes)
    }

    /// Joins an existing fetch or registers a leader with cancellation cleanup.
    pub(super) fn begin_or_join(self: &Arc<Self>, key: String) -> Option<InflightRequest> {
        if key.len() > MAX_CACHE_KEY_BYTES {
            return None;
        }
        let mut inflight = self.inflight.lock().ok()?;
        if let Some(entry) = inflight.get(&key) {
            return Some(InflightRequest::Follower(entry.receiver.clone()));
        }
        if inflight.len() >= MAX_INFLIGHT_ENTRIES {
            return None;
        }
        let id = NEXT_INFLIGHT_ID.fetch_add(1, Ordering::Relaxed);
        if id == u64::MAX {
            return None;
        }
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

/// Removes expired entries and updates approximate size accounting.
fn prune_expired(state: &mut CacheState, now: Instant) {
    let expired_keys = state
        .entries
        .iter()
        .filter(|(_, entry)| entry.expires_at <= now)
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    for key in expired_keys {
        remove_entry(state, &key);
    }
}

/// Removes one completed entry while keeping the byte accounting consistent.
fn remove_entry(state: &mut CacheState, key: &str) {
    if let Some(entry) = state.entries.remove(key) {
        state.bytes = state.bytes.saturating_sub(entry.accounted_bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CacheState, CachedHttpEntry, HttpCache, InflightRequest, MAX_CACHE_BYTES,
        MAX_CACHE_ENTRIES, MAX_CACHE_ENTRY_BYTES, MAX_CACHE_KEY_BYTES, prune_expired,
    };
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn cache_rejects_oversized_entries_keys_and_zero_ttl() {
        let cache = HttpCache::default();
        cache.insert("zero-ttl".to_string(), Arc::from("payload"), 0);
        cache.insert(
            "oversized".to_string(),
            Arc::from("x".repeat(MAX_CACHE_ENTRY_BYTES)),
            60,
        );
        cache.insert(
            "k".repeat(MAX_CACHE_KEY_BYTES + 1),
            Arc::from("payload"),
            60,
        );
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.entry_bytes(), 0);
    }

    #[test]
    fn cache_evicts_entries_to_count_and_byte_budgets() {
        let cache = HttpCache::default();
        for i in 0..=MAX_CACHE_ENTRIES {
            cache.insert(format!("entry-{i}"), Arc::from("x"), 60);
        }
        assert!(cache.entry_count() <= MAX_CACHE_ENTRIES);
        assert!(cache.entry_bytes() <= MAX_CACHE_BYTES);

        let large_cache = HttpCache::default();
        let payload: Arc<str> = Arc::from("x".repeat(MAX_CACHE_ENTRY_BYTES / 2));
        for i in 0..5 {
            large_cache.insert(format!("large-{i}"), Arc::clone(&payload), 60);
        }
        assert!(large_cache.entry_count() < 5);
        assert!(large_cache.entry_bytes() <= MAX_CACHE_BYTES);
    }

    #[test]
    fn cache_replacement_updates_byte_accounting() {
        let cache = HttpCache::default();
        cache.insert("key".to_string(), Arc::from("first"), 60);
        cache.insert("key".to_string(), Arc::from("second"), 60);
        assert_eq!(cache.entry_count(), 1);
        assert_eq!(cache.entry_bytes(), "key".len() + "second".len());
        assert_eq!(cache.get("key").as_deref(), Some("second"));
    }

    #[test]
    fn cache_prunes_expired_entries_and_releases_bytes() {
        let mut state = CacheState::default();
        let key = "key".to_string();
        let payload: Arc<str> = Arc::from("payload");
        let accounted_bytes = key.len() + payload.len();
        state.bytes = accounted_bytes;
        state.entries.insert(
            key,
            CachedHttpEntry {
                expires_at: Instant::now(),
                payload,
                accounted_bytes,
            },
        );
        assert!(state.bytes > 0);
        let now = Instant::now();
        prune_expired(&mut state, now + Duration::from_millis(1));
        assert_eq!(state.entries.len(), 0);
        assert_eq!(state.bytes, 0);
    }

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
        leader.finish(Ok(Arc::from("payload")));
        assert!(follower.borrow().as_ref().is_some_and(|result| {
            result
                .as_ref()
                .is_ok_and(|payload| payload.as_ref() == "payload")
        }));
        assert!(matches!(
            cache.begin_or_join("key".to_string()),
            Some(InflightRequest::Leader(_))
        ));
    }

    #[test]
    fn inflight_key_registry_is_bounded() {
        let cache = Arc::new(HttpCache::default());
        let mut leaders = Vec::new();
        while let Some(InflightRequest::Leader(leader)) =
            cache.begin_or_join(format!("key-{}", leaders.len()))
        {
            leaders.push(leader);
        }
        assert!(leaders.len() <= super::MAX_INFLIGHT_ENTRIES);
    }
}
