//! Bounded, TTL-capable, namespace-isolated in-memory KV store for `linguist.kv`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Maximum total KV entries retained across all scopes.
const MAX_KV_ENTRIES: usize = 4096;
/// Maximum total approximate bytes retained across all entries (4 MiB).
const MAX_KV_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// Maximum size for a single key in bytes.
const MAX_KEY_BYTES: usize = 256;
/// Maximum size for a single JSON value in bytes (64 KiB).
const MAX_VALUE_BYTES: usize = 64 * 1024;
/// Default TTL when callers omit or pass zero TTL (24 hours).
const DEFAULT_TTL_SECS: u64 = 86_400;
/// Maximum TTL permitted (30 days).
const MAX_TTL_SECS: u64 = 30 * 86_400;

/// One namespaced KV entry with expiration tracking.
#[derive(Debug, Clone)]
struct KvEntry {
    /// Expiration instant.
    expires_at: Instant,
    /// Serialized JSON value.
    value: Value,
    /// Approximate byte budget consumed by `(full_key, serialized_value)`.
    accounted_bytes: usize,
}

/// Internal mutex-protected state.
#[derive(Debug, Default)]
struct KvState {
    /// Entries keyed by `"{scope}\0{key}"`.
    entries: HashMap<String, KvEntry>,
    /// Approximate bytes retained.
    bytes: usize,
}

/// Thread-safe bounded KV store exposed to scripts as `linguist.kv`.
#[derive(Debug, Default)]
pub(super) struct ScriptKvStore {
    /// Shared map + accounting.
    state: Mutex<KvState>,
}

impl ScriptKvStore {
    /// Reads a JSON value if present and unexpired.
    pub(super) fn get(&self, scope: &str, key: &str) -> Option<Value> {
        let full_key = scoped_key(scope, key)?;
        let mut guard = self.state.lock().ok()?;
        let now = Instant::now();
        if guard
            .entries
            .get(&full_key)
            .is_some_and(|e| e.expires_at <= now)
        {
            remove_entry(&mut guard, &full_key);
            return None;
        }
        guard.entries.get(&full_key).map(|e| e.value.clone())
    }

    /// Stores a JSON value under `(scope, key)` with bounded size and TTL.
    pub(super) fn set(&self, scope: &str, key: &str, value: Value, ttl_secs: Option<u64>) -> bool {
        let Some(full_key) = scoped_key(scope, key) else {
            return false;
        };
        let Ok(encoded) = serde_json::to_vec(&value) else {
            return false;
        };
        if encoded.len() > MAX_VALUE_BYTES {
            return false;
        }
        let ttl = ttl_secs
            .filter(|t| *t > 0)
            .unwrap_or(DEFAULT_TTL_SECS)
            .min(MAX_TTL_SECS);
        let now = Instant::now();
        let Some(expires_at) = now.checked_add(Duration::from_secs(ttl)) else {
            return false;
        };
        let accounted_bytes = full_key.len().saturating_add(encoded.len());
        if accounted_bytes > MAX_KV_TOTAL_BYTES {
            return false;
        }
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        prune_expired(&mut guard, now);
        remove_entry(&mut guard, &full_key);
        while guard.entries.len() >= MAX_KV_ENTRIES
            || guard.bytes.saturating_add(accounted_bytes) > MAX_KV_TOTAL_BYTES
        {
            let Some(oldest) = guard
                .entries
                .iter()
                .min_by_key(|(_, e)| e.expires_at)
                .map(|(k, _)| k.clone())
            else {
                return false;
            };
            remove_entry(&mut guard, &oldest);
        }
        guard.bytes = guard.bytes.saturating_add(accounted_bytes);
        guard.entries.insert(
            full_key,
            KvEntry {
                expires_at,
                value,
                accounted_bytes,
            },
        );
        true
    }

    /// Deletes an entry under `(scope, key)` and returns whether one existed.
    pub(super) fn del(&self, scope: &str, key: &str) -> bool {
        let Some(full_key) = scoped_key(scope, key) else {
            return false;
        };
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        remove_entry(&mut guard, &full_key)
    }

    /// Atomically increments an integer counter and returns its new value.
    pub(super) fn incr(
        &self,
        scope: &str,
        key: &str,
        delta: i64,
        ttl_secs: Option<u64>,
    ) -> Option<i64> {
        let full_key = scoped_key(scope, key)?;
        let ttl = ttl_secs
            .filter(|t| *t > 0)
            .unwrap_or(DEFAULT_TTL_SECS)
            .min(MAX_TTL_SECS);
        let now = Instant::now();
        let expires_at = now.checked_add(Duration::from_secs(ttl))?;
        let mut guard = self.state.lock().ok()?;
        prune_expired(&mut guard, now);

        let current = guard
            .entries
            .get(&full_key)
            .and_then(|e| e.value.as_i64())
            .unwrap_or(0);
        let next = current.saturating_add(delta);
        let next_val = Value::Number(next.into());
        let accounted_bytes = full_key.len().saturating_add(24);
        remove_entry(&mut guard, &full_key);
        while guard.entries.len() >= MAX_KV_ENTRIES
            || guard.bytes.saturating_add(accounted_bytes) > MAX_KV_TOTAL_BYTES
        {
            let oldest = guard
                .entries
                .iter()
                .min_by_key(|(_, e)| e.expires_at)
                .map(|(k, _)| k.clone())?;
            remove_entry(&mut guard, &oldest);
        }
        guard.bytes = guard.bytes.saturating_add(accounted_bytes);
        guard.entries.insert(
            full_key,
            KvEntry {
                expires_at,
                value: next_val,
                accounted_bytes,
            },
        );
        Some(next)
    }
}

/// Builds a bounded scope-qualified key.
fn scoped_key(scope: &str, key: &str) -> Option<String> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES || scope.is_empty() {
        return None;
    }
    Some(format!("{scope}\0{key}"))
}

/// Evicts expired entries and updates accounting.
fn prune_expired(state: &mut KvState, now: Instant) {
    let expired: Vec<String> = state
        .entries
        .iter()
        .filter(|(_, e)| e.expires_at <= now)
        .map(|(k, _)| k.clone())
        .collect();
    for k in expired {
        remove_entry(state, &k);
    }
}

/// Removes one entry while decrementing retained byte counters.
fn remove_entry(state: &mut KvState, key: &str) -> bool {
    if let Some(entry) = state.entries.remove(key) {
        state.bytes = state.bytes.saturating_sub(entry.accounted_bytes);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::ScriptKvStore;
    use serde_json::json;

    #[test]
    fn isolates_scopes_and_supports_atomic_incr_and_del() {
        let kv = ScriptKvStore::default();
        assert_eq!(kv.incr("msv_a", "rr", 1, Some(60)), Some(1));
        assert_eq!(kv.incr("msv_a", "rr", 1, Some(60)), Some(2));
        assert_eq!(kv.incr("msv_b", "rr", 1, Some(60)), Some(1));

        assert!(kv.set("msv_a", "cd:k1", json!(true), Some(60)));
        assert_eq!(kv.get("msv_a", "cd:k1"), Some(json!(true)));
        assert_eq!(kv.get("msv_b", "cd:k1"), None);

        assert!(kv.del("msv_a", "cd:k1"));
        assert_eq!(kv.get("msv_a", "cd:k1"), None);
    }
}
