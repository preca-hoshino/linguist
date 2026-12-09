//! TTL and singleflight cache structures shared by script HTTP invocations.

use std::collections::HashMap;
use std::sync::Mutex;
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

/// Map of inflight HTTP requests keyed by cache key.
type InflightHttpMap = Mutex<HashMap<String, watch::Receiver<Option<Result<String, String>>>>>;

/// Thread-safe Singleflight + TTL memory cache for `linguist.http`.
#[derive(Debug, Default)]
pub(super) struct HttpCache {
    /// Completed cached entries keyed by `cacheKey`.
    pub(super) entries: Mutex<HashMap<String, CachedHttpEntry>>,
    /// Active inflight fetches keyed by `cacheKey`.
    pub(super) inflight: InflightHttpMap,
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
}
